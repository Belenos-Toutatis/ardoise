import { describe, expect, it } from 'vitest';
import { closeKey } from './close-keys';
import { isGuideKey } from './guide';
import { boxKey, cardKey, isUndoKey, libraryKey, searchClears, type LibraryKeyState } from './library-keys';
import { LIBRARY_KEY_CONTEXTS, LIBRARY_SHORTCUTS } from './library-shortcuts';
import type { KeyInput } from './live-keys';
import { chordEvents, keyPress, type LibraryKeyContext, type Shortcut, type ShortcutKey } from './shortcuts';
import { SWEEP_KEYS, SWEEP_MODIFIERS, sweepShortcuts } from './shortcuts-sweep';

/** What the mappings' commands are in the words of the table. */
const WORDS: Record<string, string> = { clearSelection: 'deselect', closePanel: 'close' };

/**
 * What the library does with a key, as the events go: F1 and Ctrl + Q (`App.svelte`), a dialog's closing keys (`Modal`),
 * then what has the focus (a card, its box, the search field), then the window (`Home`, then the « Annuler » banner).
 */
function libraryDoes(e: KeyInput, context: LibraryKeyContext): string | null {
  if (closeKey(e) === 'quit') return 'quit';
  if (isGuideKey(e)) return 'guide';
  if (context.dialog && (e.key === 'Escape' || closeKey(e) === 'close')) return 'close';

  let taken = false;
  if (context.at === 'card') {
    const command = cardKey(e, context.reorder);
    // Escape with nothing ticked drops nothing, and goes on to the window.
    if (command === 'clearSelection') {
      if (context.selection) return 'deselect';
    } else if (command !== null) return command;
  } else if (context.at === 'box') {
    const command = boxKey(e, context.selection);
    if (command === 'trash' || command === 'rename') return command;
    taken = command === 'swallow';
  } else if (context.at === 'search' && searchClears(e, context.query ? 'x' : '')) {
    return 'clearSearch';
  }

  const state: LibraryKeyState = {
    away: false,
    dialog: context.dialog,
    textField: context.typing,
    list: false,
    menu: false,
    onPage: context.at === 'page' && !context.dialog,
    selection: context.selection,
    panel: context.panel,
  };
  const input = { ...e, defaultPrevented: taken };
  const command = libraryKey(input, state);
  if (command !== null) return command === 'swallow' ? null : (WORDS[command] ?? command);
  return isUndoKey(input, state) ? 'undo' : null;
}

function inContext(key: { in?: Partial<LibraryKeyContext> }, context: LibraryKeyContext): boolean {
  return Object.entries(key.in ?? {}).every(([field, value]) => (context as unknown as Record<string, unknown>)[field] === value);
}

describe('the library shortcut table', () => {
  it('agrees with the key mappings, both ways', () => {
    expect(sweepShortcuts(LIBRARY_SHORTCUTS, LIBRARY_KEY_CONTEXTS, libraryDoes)).toEqual([]);
  });

  it('is swept in every place of the library, with each thing that changes what a key does', () => {
    const places = new Set(LIBRARY_KEY_CONTEXTS.map((c) => (c.dialog ? 'dialog' : c.at)));
    expect([...places].sort()).toEqual(['box', 'card', 'dialog', 'page', 'search']);
    for (const field of ['selection', 'reorder', 'panel', 'dialog', 'query'] as const) {
      expect(new Set(LIBRARY_KEY_CONTEXTS.map((c) => c[field])), field).toEqual(new Set([false, true]));
    }
    expect(new Set(LIBRARY_KEY_CONTEXTS.map((c) => JSON.stringify(c))).size).toBe(LIBRARY_KEY_CONTEXTS.length);
    for (const c of LIBRARY_KEY_CONTEXTS) {
      expect(c.typing).toBe(c.at === 'search');
      expect(c.onNote).toBe(c.at === 'card' || c.at === 'box');
    }
  });

  it('lists every kind of action the mappings give over the swept keys, so none escapes the sweep', () => {
    const swept = new Set<string>();
    for (const context of LIBRARY_KEY_CONTEXTS) {
      for (const name of SWEEP_KEYS) {
        for (const mods of SWEEP_MODIFIERS) {
          const done = libraryDoes(keyPress(name, undefined, mods), context);
          if (done) swept.add(done);
        }
      }
    }
    const listed = new Set(LIBRARY_SHORTCUTS.flatMap((entry) => entry.keys.map((key) => key.does)));
    expect([...swept].sort()).toEqual([...listed].sort());
  });

  it('gives each chord one meaning in each context', () => {
    for (const context of LIBRARY_KEY_CONTEXTS) {
      const seen = new Map<string, string>();
      for (const entry of LIBRARY_SHORTCUTS) {
        for (const key of entry.keys) {
          if (!inContext(key, context)) continue;
          for (const event of chordEvents(key.chord)) {
            const id = JSON.stringify([event.key.toLowerCase(), !!event.ctrlKey, !!event.shiftKey, !!event.altKey]);
            const previous = seen.get(id);
            expect(previous === undefined || previous === key.does, `${entry.id}: ${id} is also "${previous}"`).toBe(true);
            seen.set(id, key.does);
          }
        }
      }
    }
  });

  it('a list that lies about the library fails, both ways', () => {
    const copy = () => structuredClone(LIBRARY_SHORTCUTS) as Shortcut<LibraryKeyContext>[];
    const sweep = (table: Shortcut<LibraryKeyContext>[]) => sweepShortcuts(table, LIBRARY_KEY_CONTEXTS, libraryDoes);
    const entry = (table: Shortcut<LibraryKeyContext>[], id: string) => table.find((candidate) => candidate.id === id)!;

    const lying = copy();
    delete entry(lying, 'rename').keys[0].in; // F2 does nothing away from a note
    expect(sweep(lying).some((p) => p.includes('"rename"') && p.includes('gives nothing'))).toBe(true);

    for (const [id, sentence] of [
      ['newNote', 'Ctrl + n gives "newNote"'],
      ['help', '? gives "help"'],
      ['undo', 'Ctrl + z gives "undo"'],
      ['open', 'Enter gives "open"'],
    ] as const) {
      const table = copy();
      (entry(table, id).keys as ShortcutKey<LibraryKeyContext>[]).splice(0, 1);
      const problems = sweep(table);
      expect(problems.some((p) => p.includes(sentence) && p.includes('no entry of the table lists')), `${id}: ${problems[0]}`).toBe(true);
    }
  });
});

describe('the keys of the library', () => {
  const state: LibraryKeyState = {
    away: false,
    dialog: false,
    textField: false,
    list: false,
    menu: false,
    onPage: true,
    selection: false,
    panel: false,
  };
  const press = (key: string, extra: Partial<KeyInput> = {}, over: Partial<LibraryKeyState> = {}) =>
    libraryKey({ key, ...extra }, { ...state, ...over });

  it('`?` shows the list, with Shift as a French keyboard types it or without, but never where it is typed or covered', () => {
    expect(press('?', { shiftKey: true, code: 'KeyM' })).toBe('help');
    expect(press('?')).toBe('help');
    expect(press('?', {}, { panel: true, selection: true })).toBe('help');
    for (const over of [{ textField: true }, { dialog: true }, { away: true }, { menu: true }]) {
      expect(press('?', { shiftKey: true }, over), JSON.stringify(over)).toBeNull();
    }
    expect(press('?', { ctrlKey: true })).toBeNull();
    expect(press('?', { altKey: true })).toBeNull();
    expect(press('?', { repeat: true })).toBe('swallow');
    // The key of « , » alone, on the same keycap.
    expect(press(',', { code: 'KeyM' })).toBeNull();
  });

  it('keeps the web view from printing in every case, and prints only from the library with no dialog', () => {
    const p = { ctrlKey: true };
    expect(press('p', p)).toBe('print');
    expect(press('p', p, { textField: true })).toBe('print');
    expect(press('p', p, { away: true })).toBe('swallow');
    expect(press('p', p, { dialog: true })).toBe('swallow');
    expect(press('p', { ctrlKey: true, repeat: true })).toBe('swallow');
  });

  it('leaves a list its Escape, and Delete to the page alone', () => {
    const selection = true;
    expect(press('Escape', {}, { selection, list: true })).toBeNull();
    expect(press('Delete', {}, { selection, onPage: false })).toBeNull();
    expect(press('Delete', { repeat: true }, { selection })).toBe('swallow');
  });

  it('Ctrl + Z is another\'s under the editor, a dialog or in a text field', () => {
    const z = { key: 'z', ctrlKey: true };
    expect(isUndoKey(z, state)).toBe(true);
    for (const over of [{ away: true }, { dialog: true }, { textField: true }]) expect(isUndoKey(z, { ...state, ...over })).toBe(false);
    expect(isUndoKey({ ...z, defaultPrevented: true }, state)).toBe(false);
    expect(isUndoKey({ ...z, shiftKey: true }, state)).toBe(false);
  });

  it('nothing of the window acts under the editor or live mode', () => {
    for (const name of SWEEP_KEYS) {
      for (const mods of SWEEP_MODIFIERS) {
        const command = libraryKey(keyPress(name, undefined, mods), { ...state, away: true, selection: true, panel: true });
        expect(command === null || command === 'swallow', `${name} ${JSON.stringify(mods)}: ${command}`).toBe(true);
      }
    }
  });
});
