// @vitest-environment jsdom
/**
 * Several undos on one note, one after the other (`lib/undone-versions.ts`): the undo of the newest action rewrites the
 * file, and the older actions of the same note can still be undone over what that undo wrote. A change made by someone
 * else between two undos is never overwritten.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { undoNotice } from '../../lib/library-activity.svelte';
import { freshStamp, mockLibrary, notifyLibraryChanged, resetMockLibrary, type StoredNote } from '../../lib/mock-data';
import { renderHome, type Ui } from './library-test-helpers';

let ui: Ui | null = null;
const realDuration = undoNotice.durationMs;

beforeEach(() => {
  resetMockLibrary();
  try {
    localStorage.clear();
  } catch {
    // No storage: nothing to clear.
  }
});

afterEach(() => {
  ui?.destroy();
  ui = null;
  undoNotice.durationMs = realDuration;
  vi.restoreAllMocks();
});

const NOTE = 'Réunion parents';
const stored = (title = NOTE): StoredNote => [...mockLibrary().notes.values()].find((s) => s.note.title === title)!;
const width = (title = NOTE) => stored(title).note.page.width;

async function render(): Promise<Ui> {
  ui = await renderHome();
  return ui;
}

function drag(type: string): Event {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperty(event, 'dataTransfer', { value: { setData: () => undefined, effectAllowed: 'none', dropEffect: 'none' } });
  return event;
}

async function dropOn(view: Ui, title: string, selector: string): Promise<void> {
  view.card(title).querySelector('.card-open')!.dispatchEvent(drag('dragstart'));
  await view.settle();
  view.q(selector)!.dispatchEvent(drag('drop'));
  await view.settle();
}

async function turnRight(view: Ui, title = NOTE): Promise<void> {
  const before = width(title);
  await view.choose(title, 'Tourner à droite');
  await vi.waitFor(() => expect(width(title)).not.toBe(before));
  await vi.waitFor(() => expect(view.q('.activity-progress')).toBeNull());
  await view.settle();
}

const ctrlZ = (view: Ui) => view.key(document.body, 'z', { ctrlKey: true });
const failures = (view: Ui) => view.q('.activity-failures')?.textContent ?? '';

/** Someone else (another computer, through the sync) saves the note. */
function changedElsewhere(title = NOTE): void {
  stored(title).note.tags = ['ailleurs'];
  stored(title).stamp = freshStamp();
  notifyLibraryChanged();
}

describe('undoing several actions on one note', () => {
  it('two turns, then two undos: the note is back the way it was', async () => {
    const view = await render();
    const drawing = JSON.stringify(stored().note.page);
    await turnRight(view);
    await turnRight(view);
    await ctrlZ(view);
    await vi.waitFor(() => expect(width()).toBe(21600));
    await ctrlZ(view);
    await vi.waitFor(() => expect(JSON.stringify(stored().note.page)).toBe(drawing));
    expect(failures(view)).toBe('');
  });

  it('the two undos asked in the same moment are both done', async () => {
    const view = await render();
    await turnRight(view);
    await turnRight(view);
    for (let i = 0; i < 2; i++) {
      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'z', ctrlKey: true, bubbles: true, cancelable: true }));
    }
    await vi.waitFor(() => expect(view.text()).toContain('Rotation annulée'));
    await vi.waitFor(() => expect(width()).toBe(29700));
    await view.settle();
    expect(width()).toBe(29700);
    expect(failures(view)).toBe('');
  });

  it('a move, then a favourite: both are undone', async () => {
    const view = await render();
    await dropOn(view, NOTE, '[data-binder="Classe"]');
    await dropOn(view, NOTE, '[data-view="favorites"]');
    expect(stored().binder).toBe('Classe');
    expect(stored().note.favorite).toBe(true);
    await ctrlZ(view);
    await vi.waitFor(() => expect(stored().note.favorite).toBe(false));
    await ctrlZ(view);
    await vi.waitFor(() => expect(stored().binder).toBe('Perso'));
    expect(failures(view)).toBe('');
  });

  it('a move, a tag and a turn: all three are undone', async () => {
    const view = await render();
    const tags = [...stored().note.tags];
    await dropOn(view, NOTE, '[data-binder="Classe"]');
    await dropOn(view, NOTE, '[data-tag="physique"]');
    expect(stored().note.tags).toContain('physique');
    await turnRight(view);
    await ctrlZ(view);
    await vi.waitFor(() => expect(width()).toBe(29700));
    await ctrlZ(view);
    await vi.waitFor(() => expect(stored().note.tags).toEqual(tags));
    await ctrlZ(view);
    await vi.waitFor(() => expect(stored().binder).toBe('Perso'));
    expect(failures(view)).toBe('');
  });

  it('a favourite taken back from its own notice leaves a later turn to undo', async () => {
    const view = await render();
    await dropOn(view, NOTE, '[data-view="favorites"]');
    await turnRight(view);
    await view.click(view.button('Annuler', view.all('.activity-offer')[0]));
    await vi.waitFor(() => expect(stored().note.favorite).toBe(false));
    await ctrlZ(view);
    await vi.waitFor(() => expect(width()).toBe(29700));
    expect(failures(view)).toBe('');
  });

  it('two changes of date, then two undos: the first date is back', async () => {
    const view = await render();
    const first = stored().note.created;
    const change = async (value: string) => {
      const before = stored().note.created;
      await view.choose(NOTE, 'Changer la date…');
      await view.type(view.q<HTMLInputElement>('#note-date'), value);
      await view.click(view.q('[data-action="date-apply"]'));
      await vi.waitFor(() => expect(stored().note.created).not.toBe(before));
      await view.settle();
    };
    await change('2026-09-01T10:00');
    const second = stored().note.created;
    await change('2026-08-01T10:00');
    await ctrlZ(view);
    await vi.waitFor(() => expect(stored().note.created).toBe(second));
    await ctrlZ(view);
    await vi.waitFor(() => expect(stored().note.created).toBe(first));
    expect(failures(view)).toBe('');
  });
});

describe('a change made by someone else is never undone over', () => {
  it('between the two undos: the second is refused and says so', async () => {
    const view = await render();
    await turnRight(view);
    await turnRight(view);
    await ctrlZ(view);
    await vi.waitFor(() => expect(width()).toBe(21600));
    changedElsewhere();
    await view.settle();
    await ctrlZ(view);
    await vi.waitFor(() => expect(failures(view)).toContain(NOTE));
    expect(width()).toBe(21600);
    expect(stored().note.tags).toEqual(['ailleurs']);
  });

  it('between the two actions: the first stays, only the second is undone', async () => {
    const view = await render();
    await dropOn(view, NOTE, '[data-binder="Classe"]');
    changedElsewhere();
    await view.settle();
    await dropOn(view, NOTE, '[data-view="favorites"]');
    await ctrlZ(view);
    await vi.waitFor(() => expect(stored().note.favorite).toBe(false));
    await ctrlZ(view);
    await vi.waitFor(() => expect(failures(view)).toContain(NOTE));
    expect(stored().binder).toBe('Classe');
    expect(stored().note.tags).toEqual(['ailleurs']);
  });
});

describe('two files with the same id (a copy made by the sync)', () => {
  it('takes the tag back from the file that got it, not from its twin', async () => {
    const library = mockLibrary();
    const [path, original] = [...library.notes].find(([, s]) => s.note.title === NOTE)!;
    original.note.tags = ['physique'];
    const copyPath = path.replace('.ardoise', ' (conflicted copy).ardoise');
    const copy: StoredNote = { note: { ...structuredClone(original.note), title: 'Copie', tags: [] }, stamp: freshStamp(), binder: original.binder };
    // The original comes last in the listing, as Rust sorts the two paths.
    library.notes.delete(path);
    library.notes.set(copyPath, copy);
    library.notes.set(path, original);
    ui = await renderHome('fr', 4);
    const view = ui;
    await dropOn(view, 'Copie', '[data-tag="physique"]');
    expect(copy.note.tags).toEqual(['physique']);
    await ctrlZ(view);
    await vi.waitFor(() => expect(copy.note.tags).toEqual([]));
    expect(original.note.tags).toEqual(['physique']);
  });
});
