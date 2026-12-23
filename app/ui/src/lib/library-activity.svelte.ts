/**
 * What the library screen shows of its longer operations (milestone M10): the progress of an
 * operation on several notes (stoppable between two notes), the notes it could not handle, and
 * for a few seconds afterwards a notice with « Annuler » that undoes it (turning the notes
 * back, restoring the trashed ones). `ActivityBanner.svelte` draws it; `LibraryState` owns one.
 *
 * Operations on several notes run one at a time: one asked while another runs waits for it, and so do
 * the undos, each of which finds what the one before it left (`undone-versions.ts`). Notices pile up (the last few),
 * each with its own delay, so that a notice never takes the place of another one still useful.
 *
 * Every undo ends with the same kind of notice (`undone`, `docs/design/interface.md`, "Undoing in
 * the library"): it says what was undone and what became of the notes, « Mise à la corbeille
 * annulée : « Titre » est de retour dans son classeur. », polite to a screen reader, gone after a
 * few seconds; an undo that cannot be done says so under « failures » (`refused`) and changes nothing.
 * Ctrl+Z undoes the newest undo there is: a notice still on display, or a step kept beyond its notice
 * (`show`'s `keep`: the free order's, which one undoes several times in a row, well after the notice went).
 */
import { api, errorMessage, type BinderDeleted, type FailedNote, type TrashedNotes } from './api';
import { currentLocale, t, tn } from './i18n.svelte';
import { opposite, runBatch, turnNote, type BatchFailure, type BatchOutcome, type BatchTarget, type TurnDirection } from './library-batch';
import { displayTitle } from './library-logic';
import type { FileStamp, NoteSummary } from './note';
import { UndoneVersions, type NoteVersion } from './undone-versions';

/** How long a notice stays, in milliseconds (paused while the pointer or the focus is on it); tests change it. */
export const undoNotice = { durationMs: 8000 };

export interface Progress {
  /** Translation key of the label, with `{done}` and `{total}`. */
  label: string;
  done: number;
  total: number;
  stopping: boolean;
}

/** Notices kept on display at most; older ones go first. */
const MAX_OFFERS = 3;

export interface Offer {
  id: number;
  message: string;
  /** False for a plain confirmation (after an undo): no « Annuler » button. */
  undoable: boolean;
  /** False when something else says the same to a screen reader (the notice is then not a live region). */
  live: boolean;
}

/** What a notice may ask of `show`. */
export interface ShowOptions {
  /** The undo outlives the notice: Ctrl+Z still runs it once the notice is gone (at most `MAX_KEPT` of them). */
  keep?: boolean;
  /** Notices of one group replace each other: a new one takes the place of the one before it. */
  group?: string;
  /** Not a live region: the screen reader is told by another way. */
  silent?: boolean;
}

/** Undo steps kept beyond their notice at most. */
const MAX_KEPT = 50;

/** A note an action wrote: the version before it, and the version it wrote. */
interface Written extends BatchTarget {
  before: NoteVersion;
  wrote: NoteVersion;
}

/** Runs one write of a note among the other writes of the library (`LibraryState.inOrder`). */
export type InTurn = <T>(write: () => Promise<T>) => Promise<T>;

export class LibraryActivity {
  progress = $state<Progress | null>(null);
  /** The notes the last operation could not handle, under a heading that says what failed. */
  failures = $state<{ heading: string; items: BatchFailure[] } | null>(null);
  /** The notices on display, oldest first. */
  offers = $state<Offer[]>([]);

  #undos = new Map<number, () => Promise<void>>();
  /** The undos that outlive their notice, oldest first (`ShowOptions.keep`). */
  #kept: { id: number; group?: string; undo: () => Promise<void> }[] = [];
  #groups = new Map<number, string>();
  #timers = new Map<number, ReturnType<typeof setTimeout>>();
  #held = false;
  #ids = 0;
  #stopAsked = false;
  /** Settles when the operations asked so far are over. */
  #queue: Promise<unknown> = Promise.resolve();
  /** Settles when the undos asked so far are over. */
  #undoing: Promise<unknown> = Promise.resolve();
  /** What the undos made of the notes' files. */
  readonly versions = new UndoneVersions();

  /** `refresh` reloads the listing once an operation is over; `inTurn` runs each write of a note after those asked before it. */
  constructor(
    private readonly refresh: () => Promise<void>,
    private readonly inTurn: InTurn = (write) => write(),
  ) {}

  get busy(): boolean {
    return this.progress !== null;
  }

  /** The latest notice that can be undone (« Annuler »). */
  get latestUndoable(): Offer | null {
    return [...this.offers].reverse().find((offer) => offer.undoable) ?? null;
  }

  /** What Ctrl+Z undoes: the newest of the notices that can be undone and of the steps kept beyond theirs. */
  get nextUndoId(): number | undefined {
    const ids = [...this.offers.filter((offer) => offer.undoable).map((offer) => offer.id), ...this.#kept.map((step) => step.id)];
    return ids.length > 0 ? Math.max(...ids) : undefined;
  }

  /** Something can be undone with Ctrl+Z. */
  get canUndo(): boolean {
    return this.nextUndoId !== undefined;
  }

  /** Stops the running operation after the note being handled. */
  stop(): void {
    if (!this.progress) return;
    this.#stopAsked = true;
    this.progress = { ...this.progress, stopping: true };
  }

  /**
   * Runs `work` on each target with the progress shown under `label`, once the operations asked
   * before are over; failures are listed under the plural message `failedKey`.
   */
  private batch<R>(
    label: string,
    failedKey: string,
    targets: BatchTarget[],
    work: (target: BatchTarget) => Promise<R>,
  ): Promise<BatchOutcome<R> | null> {
    if (targets.length === 0) return Promise.resolve(null);
    this.failures = null;
    const run = this.#queue.then(() => this.run(label, failedKey, targets, work));
    this.#queue = run.catch(() => undefined);
    return run;
  }

  private async run<R>(
    label: string,
    failedKey: string,
    targets: BatchTarget[],
    work: (target: BatchTarget) => Promise<R>,
  ): Promise<BatchOutcome<R>> {
    this.#stopAsked = false;
    this.progress = { label, done: 0, total: targets.length, stopping: false };
    try {
      const outcome = await runBatch(targets, (target) => this.inTurn(() => work(target)), {
        onprogress: (done, total) => {
          if (this.progress) this.progress = { ...this.progress, done, total };
        },
        shouldStop: () => this.#stopAsked,
      });
      if (outcome.failed.length > 0) {
        this.failures = { heading: tn(failedKey, outcome.failed.length), items: outcome.failed };
      }
      return outcome;
    } finally {
      this.progress = null;
      await this.refresh();
    }
  }

  /** Turns each note a quarter turn, then offers to turn them back. `where`: where a note is when its turn comes. */
  async turn(targets: BatchTarget[], direction: TurnDirection, where = (path: string) => path): Promise<void> {
    const outcome = await this.batch('library.turn.progress', 'library.turn.failed', targets, async (target) => {
      const path = where(target.path);
      const { before, after } = await turnNote(path, direction);
      return { before: { path, stamp: before }, wrote: { path, stamp: after } };
    });
    if (!outcome || outcome.done.length === 0) return;
    const turned: Written[] = outcome.done.map(({ title, result }) => ({ path: result.wrote.path, title, ...result }));
    let message = tn(direction === 'cw' ? 'library.turn.doneRight' : 'library.turn.doneLeft', turned.length);
    const untouched = targets.length - outcome.done.length - outcome.failed.length;
    if (outcome.stopped) message += ` ${tn('library.activity.stopped', untouched)}`;
    this.show(message, () => this.turnBack(turned, direction));
  }

  /** Turns the notes back, each only if it is still the version the turn wrote. */
  private async turnBack(turned: Written[], direction: TurnDirection): Promise<void> {
    const written = new Map(turned.map((note) => [note.path, note]));
    const outcome = await this.batch('library.turn.undoProgress', 'library.turn.undoFailed', turned, async (target) => {
      const note = written.get(target.path) as Written;
      const { path, stamp } = this.versions.latest(note.wrote);
      const { after } = await turnNote(path, opposite(direction), stamp);
      this.versions.handOver(note.before, { path, stamp: after });
    });
    if (outcome && outcome.done.length > 0) {
      this.undone(tn('library.turn.undone', outcome.done.length, { title: outcome.done[0].title }));
    }
  }

  /**
   * Writes a copy of each note (`copyWord`: the translated « copie »), then offers to delete the copies. They go to
   * the trash like any deleted note, so that the undo itself can be undone. `where`: as in `turn`.
   */
  async duplicate(targets: BatchTarget[], copyWord: string, where = (path: string) => path): Promise<NoteSummary[]> {
    const outcome = await this.batch('library.duplicate.progress', 'library.duplicate.failed', targets, (target) =>
      api.duplicateNote(where(target.path), copyWord),
    );
    if (!outcome || outcome.done.length === 0) return [];
    const copies = outcome.done.map(({ result }) => result);
    let message = tn('library.duplicate.done', copies.length, { title: displayTitle(copies[0], currentLocale()) });
    const untouched = targets.length - outcome.done.length - outcome.failed.length;
    if (outcome.stopped) message += ` ${tn('library.activity.stopped', untouched)}`;
    this.show(message, () => this.removeCopies(copies));
    return copies;
  }

  /** Puts the copies a duplication made in the trash. */
  private async removeCopies(copies: NoteSummary[]): Promise<void> {
    const targets = copies.map((copy) => ({ path: this.versions.latest(copy).path, title: displayTitle(copy, currentLocale()) }));
    const outcome = await this.batch('library.duplicate.undoProgress', 'library.duplicate.undoFailed', targets, async (target) => {
      const done = await api.trashNotes([target.path]);
      if (done.failed.length > 0) throw done.failed[0].error;
      return done.trashed[0]?.id;
    });
    if (outcome && outcome.done.length > 0) {
      this.undone(tn('library.duplicate.undone', outcome.done.length, { title: outcome.done[0].title }));
    }
  }

  /**
   * The creation date of a note was changed (it was `was`, Unix milliseconds; `before` and `wrote`: its file before and
   * after): offers to put the old one back, if the note is still what the change wrote.
   */
  dateChanged(title: string, was: number, before: NoteVersion, wrote: NoteVersion): void {
    this.show(t('library.date.done', { title }), () => this.restoreDate(title, was, before, wrote));
  }

  private async restoreDate(title: string, created: number, before: NoteVersion, wrote: NoteVersion): Promise<void> {
    try {
      await this.inTurn(async () => {
        const { path, stamp } = this.versions.latest(wrote);
        this.versions.handOver(before, await api.setNoteCreated(path, created, stamp));
      });
      this.undone(t('library.date.undone', { title }));
    } catch (error) {
      this.failures = { heading: t('library.date.undoFailed'), items: [{ path: wrote.path, title, message: errorMessage(error) }] };
    } finally {
      await this.refresh();
    }
  }

  /** After `trash_notes`: lists the notes that stayed, and offers to restore the others. */
  trashed(done: TrashedNotes, titleOf: (path: string) => string): void {
    this.listFailures(tn('library.trashUndo.trashFailed', done.failed.length), done.failed, titleOf);
    this.offerRestore(done.trashed.map(({ path, id }) => ({ path: id, title: titleOf(path) })));
  }

  /**
   * After notes went to the trash: offers to restore them. Each target's `path` is the id of its
   * trash entry, `title` the note's title.
   */
  offerRestore(entries: BatchTarget[], message = tn('library.trashUndo.done', entries.length)): void {
    if (entries.length === 0) return;
    this.show(message, () => this.restore(entries));
  }

  private async restore(
    entries: BatchTarget[],
    done = (count: number, title: string) => tn('library.trashUndo.restored', count, { title }),
  ): Promise<void> {
    const outcome = await this.batch('library.trashUndo.progress', 'library.trashUndo.failed', entries, (entry) =>
      api.trashRestore(entry.path),
    );
    if (outcome && outcome.done.length > 0) this.undone(done(outcome.done.length, outcome.done[0].title));
  }

  /**
   * After a binder was deleted (`done`, from `delete_binder`): lists the notes that could not go
   * to the trash, says which folders were kept for the other files they hold, and offers to bring
   * the binder back with its notes, then the free orders it had (`putOrdersBack`, which returns the
   * reason when one could not be written).
   */
  binderDeleted(binder: string, name: string, done: BinderDeleted, putOrdersBack: () => Promise<string | null>): void {
    this.listFailures(tn('library.binder.deleteFailed', done.failed.length), done.failed, baseName);
    const entries = done.trashed.map((entry) => ({ path: entry.id, title: entry.title?.trim() || baseName(entry.original) }));
    let message =
      entries.length === 0 ? t('library.binder.deletedEmpty', { name }) : tn('library.binder.deleted', entries.length, { name });
    const kept = deepestFolders(done.kept);
    if (kept.length > 0) {
      const folders = kept.map((folder) => t('library.binder.folder', { name: folder })).join(', ');
      message += ` ${tn('library.binder.kept', kept.length, { folders })}`;
    }
    this.show(message, async () => {
      // The binder itself first: an empty one has no note to bring it back.
      await this.inTurn(() => api.createBinder(binder).catch(() => undefined));
      if (entries.length > 0) await this.restore(entries, (count) => tn('library.binder.restored', count, { name }));
      const refusal = await this.inTurn(putOrdersBack);
      await this.refresh();
      if (entries.length === 0) this.undone(t('library.binder.restoredEmpty', { name }));
      // The notes that could not be restored, if any, matter more than their order.
      if (refusal !== null && !this.failures) this.refused(t('library.binder.orderLost', { name, message: refusal }));
    });
  }

  /**
   * Runs the undo of the notice (or kept step) `id`, by default the newest there is (Ctrl+Z), once the undos asked before
   * it are over.
   */
  async undo(id = this.nextUndoId): Promise<void> {
    if (id === undefined) return;
    const undo = this.#undos.get(id) ?? this.#kept.find((step) => step.id === id)?.undo;
    this.dismissOffer(id);
    this.#kept = this.#kept.filter((step) => step.id !== id);
    if (!undo) return;
    const run = this.#undoing.then(undo);
    this.#undoing = run.catch(() => undefined);
    await run;
  }

  /** The notice every undo ends with: says what was undone, then goes by itself. */
  undone(message: string): void {
    this.show(message, null);
  }

  /** An undo that could not be done, nothing changed: said under the failures, until dismissed. */
  refused(heading: string): void {
    this.failures = { heading, items: [] };
  }

  /**
   * Shows a notice for a few seconds; with `undo`, it has an « Annuler » button. Returns the notice's number
   * (`forget` drops it and the undo it keeps).
   */
  show(message: string, undo: (() => Promise<void>) | null, options: ShowOptions = {}): number {
    const id = ++this.#ids;
    if (options.group) {
      for (const offer of this.offers) if (this.#groups.get(offer.id) === options.group) this.dismissOffer(offer.id);
      this.#groups.set(id, options.group);
    }
    if (undo) {
      this.#undos.set(id, undo);
      if (options.keep) this.#kept = [...this.#kept, { id, group: options.group, undo }].slice(-MAX_KEPT);
    }
    for (const old of this.offers.slice(0, Math.max(0, this.offers.length + 1 - MAX_OFFERS))) this.dismissOffer(old.id);
    this.offers = [...this.offers, { id, message, undoable: undo !== null, live: !options.silent }];
    this.#arm(id);
    return id;
  }

  /** Drops the notice `id` and the undo it kept, or, given a group, every notice and kept undo of that group. */
  forget(which: number | { group: string }): void {
    const matches = (id: number) => (typeof which === 'number' ? id === which : this.#groups.get(id) === which.group);
    for (const offer of this.offers) if (matches(offer.id)) this.dismissOffer(offer.id);
    this.#kept = this.#kept.filter((step) => !matches(step.id));
    for (const id of [...this.#groups.keys()]) if (matches(id) && !this.offers.some((offer) => offer.id === id)) this.#groups.delete(id);
  }

  /** Removes the notice `id`, or every notice. */
  dismissOffer(id?: number): void {
    for (const offer of this.offers) {
      if (id !== undefined && offer.id !== id) continue;
      clearTimeout(this.#timers.get(offer.id));
      this.#timers.delete(offer.id);
      this.#undos.delete(offer.id);
      // A notice of a group that has no undo kept beyond it goes from the group with it.
      if (!this.#kept.some((step) => step.id === offer.id)) this.#groups.delete(offer.id);
    }
    this.offers = id === undefined ? [] : this.offers.filter((offer) => offer.id !== id);
    if (this.offers.length === 0) this.#held = false;
    // The notice under the pointer (its « Fermer » button) is gone without a `mouseleave`: the others must not wait for one.
    else if (id !== undefined) this.release();
  }

  dismissFailures(): void {
    this.failures = null;
  }

  /**
   * Lists the notes an action could not handle. None: the list on display stays, it is that of an action that ended while
   * this one waited (what was there before goes when an action is asked, `dismissFailures`).
   */
  listFailures(heading: string, failed: FailedNote[], titleOf: (path: string) => string): void {
    if (failed.length === 0) return;
    this.failures = { heading, items: failed.map((f) => ({ path: f.path, title: titleOf(f.path), message: errorMessage(f.error) })) };
  }

  /** The pointer or the focus is on the notices: they stay until released. */
  hold(): void {
    this.#held = true;
    for (const timer of this.#timers.values()) clearTimeout(timer);
    this.#timers.clear();
  }

  release(): void {
    if (!this.#held) return;
    this.#held = false;
    for (const offer of this.offers) this.#arm(offer.id);
  }

  #arm(id: number): void {
    clearTimeout(this.#timers.get(id));
    if (this.#held) return;
    this.#timers.set(id, setTimeout(() => this.dismissOffer(id), undoNotice.durationMs));
  }
}

/** Last part of a path with either separator. */
function baseName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

/** The kept folders that hold no other kept folder (those above them are kept because of them). */
export function deepestFolders(folders: readonly string[]): string[] {
  return folders.filter((folder) => !folders.some((other) => other.startsWith(`${folder}/`)));
}
