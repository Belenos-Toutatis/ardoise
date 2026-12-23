// @vitest-environment jsdom
/**
 * The writes of the library asked one right after the other (`LibraryState.inOrder`): each finds the note where it is
 * and as it is when its turn comes, whatever the refreshes that run at the same time.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api } from './api';
import { setLocale } from './i18n.svelte';
import { LibraryState } from './library-state.svelte';
import { freshStamp, mockLibrary, notifyLibraryChanged, resetMockLibrary, type StoredNote } from './mock-data';
import { mockForeignFiles } from './mock-organize';
import type { NoteSummary } from './note';

let lib: LibraryState;
let stop: () => void;

beforeEach(async () => {
  resetMockLibrary();
  setLocale('fr');
  lib = new LibraryState();
  stop = lib.start();
  await lib.refresh();
});

afterEach(() => {
  stop();
  mockForeignFiles.clear();
  vi.restoreAllMocks();
});

const stored = (title: string): StoredNote => [...mockLibrary().notes.values()].find((s) => s.note.title === title)!;
const listed = (title: string) => lib.notes.find((note) => note.title === title)!;
const nothingFailed = () => {
  expect(lib.error).toBeNull();
  expect(lib.activity.failures).toBeNull();
};

describe('refreshes that overtake each other', () => {
  /** Listings wait until `release` lets the oldest one still waiting go. */
  function slowListings() {
    const read = api.libraryList;
    const waiting: (() => void)[] = [];
    const spy = vi.spyOn(api, 'libraryList').mockImplementation(async () => {
      const listing = await read();
      await new Promise<void>((resolve) => waiting.push(resolve));
      return listing;
    });
    return {
      waiting,
      release: async () => {
        waiting.shift()?.();
        await new Promise((resolve) => setTimeout(resolve, 0));
      },
      end: () => {
        spy.mockRestore();
        for (const resolve of waiting.splice(0)) resolve();
      },
    };
  }

  it('two quick writes on a note are both made when the watcher asks for the listing between them', async () => {
    const before = stored('Réunion parents').note.favorite ?? false;
    const listings = slowListings();
    const first = lib.toggleFavorite(listed('Réunion parents'));
    const second = lib.toggleFavorite(listed('Réunion parents'));
    await vi.waitFor(() => expect(listings.waiting).toHaveLength(2));
    // The watcher reports the first write while its own refresh still reads.
    notifyLibraryChanged();
    await vi.waitFor(() => expect(listings.waiting).toHaveLength(3));
    await listings.release();
    await listings.release();
    listings.end();
    await Promise.all([first, second]);
    expect(stored('Réunion parents').note.favorite ?? false).toBe(before);
    nothingFailed();
  });

  it('an older listing that arrives last does not replace the newer one', async () => {
    const read = api.libraryList;
    let late = () => undefined as void;
    vi.spyOn(api, 'libraryList').mockImplementationOnce(async () => {
      const listing = await read();
      await new Promise<void>((resolve) => (late = resolve));
      return listing;
    });
    const older = lib.refresh();
    stored('Réunion parents').note.title = 'Conseil de classe';
    await lib.refresh();
    late();
    await older;
    expect(lib.notes.map((note) => note.title)).toContain('Conseil de classe');
  });

  it('a refresh that failed waits for the newer one', async () => {
    vi.spyOn(api, 'libraryList').mockRejectedValueOnce(new Error('boom'));
    const failing = lib.refresh();
    stored('Réunion parents').note.title = 'Conseil de classe';
    void lib.refresh();
    await failing;
    expect(lib.notes.map((note) => note.title)).toContain('Conseil de classe');
    nothingFailed();
  });
});

describe('writes asked while others wait', () => {
  it('notes moved while their tags are being written get their tags', async () => {
    const notes = [...lib.notes];
    const tags = lib.addTags(notes, 'bilan');
    const move = lib.moveNotes(notes.map((note) => note.path), 'Archives');
    await Promise.all([tags, move]);
    nothingFailed();
    for (const { note, binder } of mockLibrary().notes.values()) {
      expect(note.tags).toContain('bilan');
      expect(binder).toBe('Archives');
    }
  });

  it('tags asked right after a move or a new title find the notes', async () => {
    const [meeting, shopping] = [listed('Réunion parents'), listed('Liste de courses')];
    await Promise.all([
      lib.moveNotes([meeting.path], 'Classe'),
      lib.retitle(shopping, 'Courses de samedi'),
      lib.addTags([meeting, shopping], 'bilan'),
      lib.setFavorite([shopping], true),
    ]);
    nothingFailed();
    expect(stored('Réunion parents').binder).toBe('Classe');
    expect(stored('Réunion parents').note.tags).toContain('bilan');
    expect(stored('Courses de samedi').note.tags).toContain('bilan');
    expect(stored('Courses de samedi').note.favorite).toBe(true);
  });

  it('a new title, a date, a turn and a copy asked while tags are written are all made', async () => {
    const note = listed('Réunion parents');
    const width = note && stored('Réunion parents').note.page.width;
    await Promise.all([
      lib.addTags([note], 'bilan'),
      lib.retitle(note, 'Conseil'),
      lib.setCreated(note, Date.UTC(2026, 7, 1)),
      lib.turnNotes([note], 'cw'),
      lib.duplicateNotes([note]),
      lib.toggleFavorite(note),
    ]);
    nothingFailed();
    const now = stored('Conseil').note;
    expect(now.tags).toContain('bilan');
    expect(now.created).toBe(Date.UTC(2026, 7, 1));
    expect(now.page.width).not.toBe(width);
    expect(stored('Conseil (copie)')).toBeDefined();
  });

  it('a star clicked in the middle of a long turn does not wait for its end', async () => {
    const notes = [...lib.notes];
    const save = api.saveNote;
    const saved: string[] = [];
    let release = () => undefined as void;
    vi.spyOn(api, 'saveNote').mockImplementation(async (...args) => {
      if (saved.length === 1) await new Promise<void>((resolve) => (release = resolve));
      saved.push(args[0]);
      return save(...args);
    });
    const turn = lib.turnNotes(notes, 'cw');
    await vi.waitFor(() => expect(saved).toHaveLength(1));
    // The first note is turned already: its file has a stamp the listing does not know yet.
    const favorite = notes[0].favorite;
    const star = lib.toggleFavorite(notes[0]);
    release();
    await star;
    expect(lib.activity.busy).toBe(true);
    await turn;
    nothingFailed();
    expect(stored(notes[0].title).note.favorite).toBe(!favorite);
  });

  it('a note asked twice to go to the trash goes once, without an error', async () => {
    const { path } = listed('Liste de courses');
    await Promise.all([lib.trashNotes([path]), lib.trashNotes([path])]);
    nothingFailed();
    expect(mockLibrary().trash.size).toBe(1);
    expect(lib.activity.offers).toHaveLength(1);
  });

  it('keeps a note selected under its new name and its new date', async () => {
    const note = listed('Liste de courses');
    lib.toggle(note.path);
    const path = await lib.retitle(note, 'Courses de samedi');
    expect(lib.selected).toEqual([path]);
    await lib.setCreated(listed('Courses de samedi'), Date.UTC(2026, 7, 1));
    expect(lib.selected).toEqual([listed('Courses de samedi').path]);
    expect(lib.selected).not.toEqual([path]);
  });

  it('a note no longer selected when its new name or its new date is listed stays unselected', async () => {
    const other = listed('Réunion parents').path;
    const change = async (write: () => Promise<unknown>) => {
      // The click that ends the rename shows another binder, where another note is then selected: the file has its new
      // name, the library is being read.
      const read = api.libraryList;
      const listing = vi.spyOn(api, 'libraryList').mockImplementation(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
        lib.clearSelection();
        lib.toggle(other);
        return read();
      });
      await write();
      listing.mockRestore();
    };
    lib.toggle(listed('Liste de courses').path);
    await change(() => lib.retitle(listed('Liste de courses'), 'Courses de samedi'));
    expect(lib.selected).toEqual([other]);
    lib.clearSelection();
    lib.toggle(listed('Courses de samedi').path);
    await change(() => lib.setCreated(listed('Courses de samedi'), Date.UTC(2026, 7, 1)));
    expect(lib.selected).toEqual([other]);
    nothingFailed();
  });

  it('an error is still said when what was asked before it is done after it', async () => {
    const [note, other] = [listed('Réunion parents'), listed('Liste de courses')];
    lib.beginDrag(other.path);
    await lib.dropOnTag('physique');
    const next: Record<string, () => Promise<unknown>> = {
      star: () => lib.toggleFavorite(other),
      tags: () => lib.addTags([other], 'bilan'),
      'undo of a drop': () => lib.activity.undo(),
      move: () => lib.moveNotes([other.path], 'Archives'),
      turn: () => lib.turnNotes([listed('Liste de courses')], 'cw'),
      trash: () => lib.trashNotes([listed('Liste de courses').path]),
      'binder deleted': () => lib.deleteBinder('Archives', 'Archives'),
    };
    for (const [name, ask] of Object.entries(next)) {
      vi.spyOn(api, 'retitleNote').mockRejectedValueOnce(new Error('disque plein'));
      await Promise.all([lib.retitle(note, 'Conseil'), ask()]);
      expect([name, lib.error]).toEqual([name, 'erreur inattendue (disque plein)']);
      expect([name, lib.activity.failures]).toEqual([name, null]);
    }
    await lib.toggleFavorite(note);
    nothingFailed();
  });

  it('the notes an action could not handle are still listed when what was asked before that is done', async () => {
    const [note, other] = [listed('Réunion parents'), listed('Liste de courses')];
    const next: Record<string, () => Promise<unknown>> = {
      turn: () => lib.turnNotes([other], 'cw'),
      move: () => lib.moveNotes([other.path], 'Archives'),
      trash: () => lib.trashNotes([listed('Liste de courses').path]),
      'binder deleted': () => lib.deleteBinder('Archives', 'Archives'),
    };
    for (const [name, ask] of Object.entries(next)) {
      vi.spyOn(api, 'moveNotes').mockResolvedValueOnce({ moved: [], failed: [{ path: note.path, error: { code: 'noteNotFound', message: '' } }] });
      await Promise.all([lib.moveNotes([note.path], 'Classe'), ask()]);
      expect([name, lib.activity.failures?.heading]).toEqual([name, "Une note n'a pas pu être déplacée :"]);
    }
    vi.spyOn(api, 'saveNote').mockRejectedValueOnce(new Error('disque plein'));
    await Promise.all([lib.turnNotes([note], 'cw'), lib.turnNotes([listed('Cours de physique')], 'cw')]);
    expect(lib.activity.failures?.items.map((item) => item.title)).toEqual(['Réunion parents']);
    await lib.moveNotes([note.path], 'Classe');
    nothingFailed();
  });
});

describe('a copy made by the sync, which carries the id of its original', () => {
  let original: StoredNote;
  let copy: NoteSummary;
  let copyPath: string;

  beforeEach(async () => {
    const { path } = listed('Réunion parents');
    original = stored('Réunion parents');
    copyPath = path.replace('.ardoise', ' (conflicted copy).ardoise');
    mockLibrary().notes.set(copyPath, {
      note: { ...structuredClone(original.note), title: 'Copie' },
      stamp: freshStamp(),
      binder: original.binder,
    });
    await lib.refresh();
    copy = listed('Copie');
  });

  /** The original is where it was, as it was. */
  const originalUntouched = async (asked: () => Promise<unknown>) => {
    const before = structuredClone([...mockLibrary().notes].filter(([path]) => path !== copyPath));
    await asked();
    expect([...mockLibrary().notes]).toEqual(before);
  };

  it('what is asked on the copy while it goes to the trash is not done to its original', async () => {
    await originalUntouched(() =>
      Promise.allSettled([
        lib.trashNotes([copyPath]),
        lib.toggleFavorite(copy),
        lib.addTags([copy], 'bilan'),
        lib.retitle(copy, 'Conseil'),
        lib.setCreated(copy, Date.UTC(2026, 7, 1)),
        lib.moveNotes([copyPath], 'Archives'),
        lib.turnNotes([copy], 'cw'),
        lib.duplicateNotes([copy]),
      ]),
    );
    expect(mockLibrary().trash.size).toBe(1);
  });

  it('Delete on a copy another computer has just removed does not trash its original', async () => {
    const other = listed('Liste de courses');
    const star = lib.toggleFavorite(other);
    const trash = lib.trashNotes([copyPath]);
    mockLibrary().notes.delete(copyPath);
    await Promise.all([star, trash]);
    expect([...mockLibrary().notes.values()]).toContain(original);
    expect(mockLibrary().trash.size).toBe(0);
  });

  it('a date typed for a copy that went meanwhile is not given to its original', async () => {
    mockLibrary().notes.delete(copyPath);
    await lib.refresh();
    await originalUntouched(() => expect(lib.setCreated(copy, Date.UTC(2026, 7, 1))).rejects.toBeDefined());
  });

  it('undoing a drop on a copy that went since changes nothing in its original', async () => {
    lib.beginDrag(copyPath);
    await lib.dropOnTag('physique');
    original.note.tags = ['physique'];
    mockLibrary().notes.delete(copyPath);
    await originalUntouched(() => lib.activity.undo());
    expect(lib.activity.failures?.items.map((item) => item.title)).toEqual(['Copie']);
  });
});

describe('a thumbnail that could not be read', () => {
  it('is asked again, and a picture that came is kept', async () => {
    const note = listed('Liste de courses');
    const read = vi.spyOn(api, 'noteThumbnail').mockRejectedValueOnce(new Error('held by another program'));
    expect(await lib.thumbnail(note.path, note.stamp)).toBeNull();
    expect(await lib.thumbnail(note.path, note.stamp)).toMatch(/^data:/);
    expect(await lib.thumbnail(note.path, note.stamp)).toMatch(/^data:/);
    expect(read).toHaveBeenCalledTimes(2);
  });
});

describe('deleting a binder that was arranged by hand', () => {
  const add = (title: string, binder: string) => {
    const from = stored('Liste de courses');
    const library = mockLibrary();
    library.binders.add(binder);
    library.notes.set(`${library.root}\\${binder.replaceAll('/', '\\')}\\${title}.ardoise`, {
      note: { ...structuredClone(from.note), id: `id-${title}`, title },
      stamp: freshStamp(),
      binder,
    });
  };
  const order = ['Beta', 'Alpha'].map((title) => `id-${title}`);

  beforeEach(async () => {
    for (const title of ['Alpha', 'Beta']) add(title, 'Cours');
    for (const title of ['Gamma', 'Delta']) add(title, 'Cours/3e B');
    mockLibrary().orders.set('Cours', order);
    mockLibrary().orders.set('Cours/3e B', ['id-Gamma', 'id-Delta']);
    await lib.refresh();
  });

  it('« Annuler » brings back the order of its notes and of its sub-binders', async () => {
    await lib.deleteBinder('Cours', 'Cours');
    expect(mockLibrary().orders.size).toBe(0);
    await lib.activity.undo();
    nothingFailed();
    expect(mockLibrary().orders.get('Cours')).toEqual(order);
    expect(mockLibrary().orders.get('Cours/3e B')).toEqual(['id-Gamma', 'id-Delta']);
    expect(lib.listing?.orders.Cours).toEqual(order);
    expect(lib.activity.offers.at(-1)?.message).toContain('est rétabli avec ses 4 notes');
  });

  it('never replaces an order made since', async () => {
    await lib.deleteBinder('Cours', 'Cours');
    // Another computer made the binder again and arranged it.
    mockLibrary().binders.add('Cours');
    mockLibrary().orders.set('Cours', ['id-Alpha', 'id-Beta']);
    await lib.activity.undo();
    nothingFailed();
    expect(mockLibrary().orders.get('Cours')).toEqual(['id-Alpha', 'id-Beta']);
    expect(mockLibrary().orders.get('Cours/3e B')).toEqual(['id-Gamma', 'id-Delta']);
  });

  it('says when the order could not be put back', async () => {
    await lib.deleteBinder('Cours', 'Cours');
    vi.spyOn(api, 'setBinderOrder').mockRejectedValue(new Error('disque plein'));
    await lib.activity.undo();
    expect(lib.activity.failures?.heading).toBe(
      "« Cours » est rétabli, mais l'ordre que vous aviez donné à ses notes n'a pas pu être remis : erreur inattendue (disque plein)",
    );
  });
});
