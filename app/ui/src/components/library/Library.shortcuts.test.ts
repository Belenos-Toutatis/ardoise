// @vitest-environment jsdom
// The library's shortcuts (docs/questions.md Q29, point 6): the small window that lists them (`?`, « Raccourcis »), and a
// probe per entry of `LIBRARY_SHORTCUTS`, which presses a chord the window shows in the mounted library and checks its
// effect (a first test fails when an entry has none). The mappings against the table: `lib/library-shortcuts.test.ts`.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { t } from '../../lib/i18n.svelte';
import { LIBRARY_SHORTCUTS } from '../../lib/library-shortcuts';
import { fileName, freshStamp, mockLibrary, notePath, resetMockLibrary, type StoredNote } from '../../lib/mock-data';
import type { Note } from '../../lib/note';
import { chordEvents } from '../../lib/shortcuts';
import { ROOT, renderHome, type Ui } from './library-test-helpers';

let ui: Ui | null = null;

beforeEach(() => {
  resetMockLibrary();
  localStorage.clear();
});

afterEach(() => {
  ui?.destroy();
  ui = null;
  vi.restoreAllMocks();
});

async function render(locale: 'fr' | 'en' = 'fr', expected = 3): Promise<Ui> {
  ui = await renderHome(locale, expected);
  return ui;
}

const dialog = () => document.querySelector<HTMLElement>('[data-dialog="library-shortcuts"]');
const button = (view: Ui) => view.q<HTMLButtonElement>('button[data-action="open-shortcuts"]')!;
const cardButton = (view: Ui, index = 0) => view.all<HTMLElement>('.note-card .card-open')[index];
const selected = (view: Ui) => view.all<HTMLInputElement>('.note-card .card-check input').filter((box) => box.checked).length;
const cards = (view: Ui) => view.all('.note-card').length;

/** Presses the `index`th chord the window shows for entry `id`, on `el`, as a keyboard does. */
async function send(view: Ui, id: string, el: Element, index = 0): Promise<KeyboardEvent> {
  const shown = LIBRARY_SHORTCUTS.find((entry) => entry.id === id)!.keys.filter((key) => key.shown !== false);
  const [press] = chordEvents(shown[index].chord);
  const event = new KeyboardEvent('keydown', {
    key: press.key,
    code: press.code,
    ctrlKey: press.ctrlKey,
    shiftKey: press.shiftKey,
    altKey: press.altKey,
    bubbles: true,
    cancelable: true,
  });
  el.dispatchEvent(event);
  await view.settle();
  return event;
}

/** Focuses a card, as the arrows or Tab do. */
function focusCard(view: Ui, index = 0): HTMLElement {
  const card = cardButton(view, index);
  card.focus();
  return card;
}

function addToClasse(title: string, created: number): void {
  const note: Note = {
    id: `id-${title}`,
    title,
    created,
    modified: created,
    page: { width: 29700, height: 21600 },
    background: { paper: 'white', template: 'blank', texture: false },
    tags: [],
    layers: [{ name: 'Calque 1', visible: true }],
    strokes: [],
    timing: 'recorded',
    origin: { kind: 'tablet' },
  };
  mockLibrary().binders.add('Classe');
  mockLibrary().notes.set(notePath(ROOT, 'Classe', fileName(note)), { note, stamp: freshStamp(), binder: 'Classe' } satisfies StoredNote);
}

/** What each entry of the table does in the library, once a chord the window shows for it is pressed. */
const PROBES: Record<string, () => Promise<void>> = {
  async find() {
    const view = await render();
    await send(view, 'find', document.body);
    expect(document.activeElement).toBe(view.q('input.search'));
  },
  async clearSearch() {
    const view = await render();
    const search = view.q<HTMLInputElement>('input.search')!;
    await view.type(search, 'zzz');
    await send(view, 'clearSearch', search);
    expect(search.value).toBe('');
  },
  async newNote() {
    const view = await render();
    const before = mockLibrary().notes.size;
    await send(view, 'newNote', document.body);
    await vi.waitFor(() => expect(mockLibrary().notes.size).toBe(before + 1));
  },
  async open() {
    const view = await render();
    await send(view, 'open', focusCard(view));
    await vi.waitFor(() => expect(view.q('.editor')).not.toBeNull());
  },
  async print() {
    const view = await render();
    await view.select(view.titles()[0]!);
    await send(view, 'print', focusCard(view));
    expect(view.q('[data-dialog="print"]')).not.toBeNull();
  },
  async navigate() {
    const view = await render();
    await send(view, 'navigate', focusCard(view), 1); // →
    expect(document.activeElement).toBe(cardButton(view, 1));
    await send(view, 'navigate', cardButton(view, 1), 5); // Fin
    expect(document.activeElement).toBe(cardButton(view, 2));
    await send(view, 'navigate', cardButton(view, 2), 4); // Début
    expect(document.activeElement).toBe(cardButton(view, 0));
  },
  async toggle() {
    const view = await render();
    await send(view, 'toggle', focusCard(view), 0); // Espace
    expect(selected(view)).toBe(1);
    await send(view, 'toggle', cardButton(view), 1); // Ctrl + Entrée
    expect(selected(view)).toBe(0);
    expect(view.q('.editor')).toBeNull();
  },
  async range() {
    const view = await render();
    await send(view, 'toggle', focusCard(view));
    await send(view, 'range', focusCard(view, 2));
    expect(selected(view)).toBe(3);
  },
  async extend() {
    const view = await render();
    await send(view, 'extend', focusCard(view), 1); // Maj + →
    expect(selected(view)).toBe(2);
    expect(document.activeElement).toBe(cardButton(view, 1));
  },
  async clicks() {
    const view = await render();
    await view.click(cardButton(view, 0), { ctrlKey: true });
    expect(selected(view)).toBe(1);
    await view.click(cardButton(view, 2), { shiftKey: true });
    expect(selected(view)).toBe(3);
    await view.click(cardButton(view, 2), { ctrlKey: true });
    expect(selected(view)).toBe(2);
  },
  async selectAll() {
    const view = await render();
    await send(view, 'selectAll', document.body);
    expect(selected(view)).toBe(3);
  },
  async deselect() {
    const view = await render();
    await send(view, 'selectAll', document.body);
    await send(view, 'deselect', document.body);
    expect(selected(view)).toBe(0);
  },
  async rename() {
    const view = await render();
    await send(view, 'rename', focusCard(view));
    expect(view.q('.rename-input')).not.toBeNull();
  },
  async trash() {
    const view = await render();
    await send(view, 'trash', focusCard(view));
    await vi.waitFor(() => expect(cards(view)).toBe(2));
  },
  async move() {
    addToClasse('Alpha', Date.UTC(2026, 9, 1));
    addToClasse('Beta', Date.UTC(2026, 9, 2));
    const view = await render('fr', 5);
    await view.click(view.q('[data-binder="Classe"]'));
    const sort = view.q<HTMLSelectElement>('select.sort')!;
    sort.value = 'binder';
    sort.dispatchEvent(new Event('change', { bubbles: true }));
    await view.settle();
    const first = view.titles()[0];
    await send(view, 'move', focusCard(view), 1); // Alt + →
    await vi.waitFor(() => expect(view.titles()[1]).toBe(first));
  },
  async undo() {
    const view = await render();
    await send(view, 'trash', focusCard(view));
    await vi.waitFor(() => expect(view.q('[data-action="undo"]')).not.toBeNull());
    await send(view, 'undo', document.body);
    await vi.waitFor(() => expect(cards(view)).toBe(3));
  },
  async cardMenu() {
    // The Menu key and Shift + F10 reach the page as a right click without a point, which the web view makes of them.
    const view = await render();
    focusCard(view).dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    await view.settle();
    expect(document.querySelector('.context-menu[role="menu"]')).not.toBeNull();
  },
  async help() {
    const view = await render();
    await send(view, 'help', focusCard(view));
    expect(dialog()).not.toBeNull();
  },
  async close() {
    const view = await render();
    const settings = () => view.q<HTMLButtonElement>('button[aria-expanded]')!;
    for (const index of [0, 1, 2]) {
      await view.click(settings());
      expect(settings().getAttribute('aria-expanded')).toBe('true');
      await send(view, 'close', document.body, index); // Échap, Ctrl + W, Ctrl + F4
      expect(settings().getAttribute('aria-expanded'), String(index)).toBe('false');
    }
  },
  // F1 and Ctrl + Q are `App.svelte`'s, for every screen (`App.guide.test.ts`): the library leaves them alone.
  async guide() {
    const view = await render();
    expect((await send(view, 'guide', focusCard(view))).defaultPrevented).toBe(false);
  },
  async quit() {
    const view = await render();
    expect((await send(view, 'quit', focusCard(view))).defaultPrevented).toBe(false);
    expect(cards(view)).toBe(3);
  },
};

describe('the library’s shortcuts act in the library', () => {
  it('has a probe for every entry of the table, and only for those', () => {
    expect(Object.keys(PROBES).sort()).toEqual(LIBRARY_SHORTCUTS.map((s) => s.id).sort());
  });

  for (const entry of LIBRARY_SHORTCUTS) {
    it(`${entry.id}`, async () => {
      await PROBES[entry.id]();
    });
  }
});

describe('the library’s window of shortcuts', () => {
  it('opens with `?` from a card, lists every entry under its heading, and gives the card its focus back on Escape', async () => {
    const view = await render();
    const card = focusCard(view);
    await view.key(card, '?', { shiftKey: true, code: 'KeyM' });
    const window_ = dialog()!;
    const modal = window_.closest<HTMLElement>('[role="dialog"]')!;
    expect(modal.querySelector('h2')!.textContent).toBe('Raccourcis de la bibliothèque');
    expect(modal.contains(document.activeElement)).toBe(true);
    expect([...window_.querySelectorAll('h3')].map((h) => h.textContent)).toEqual([
      'Ouvrir et créer',
      'Sélectionner',
      'Organiser',
      'Fenêtres',
    ]);
    expect([...window_.querySelectorAll('dt')].map((dt) => dt.dataset.shortcut)).toEqual(LIBRARY_SHORTCUTS.map((s) => s.id));
    const shows = (id: string) => window_.querySelector(`dt[data-shortcut="${id}"]`)!.textContent!.replace(/\s+/g, ' ').trim();
    expect(shows('open')).toBe('Entrée');
    expect(shows('navigate')).toBe('←, →, ↑, ↓, Début, Fin');
    expect(shows('extend')).toBe('Maj + flèches, Maj + Début ou Fin');
    expect(shows('trash')).toBe('Suppr');
    expect(shows('help')).toBe('?');
    expect(shows('close')).toBe('Échap, Ctrl + W, Ctrl + F4');
    // The window has its title and the header its « Guide » button: neither is repeated inside.
    expect(window_.querySelector('[data-action="open-guide"]')).toBeNull();

    await view.key(document.activeElement, 'Escape');
    expect(dialog()).toBeNull();
    expect(document.activeElement).toBe(card);
  });

  it('opens from the « Raccourcis » button, in English too, and closes by its « Close » button', async () => {
    const view = await render('en');
    expect(button(view).textContent!.trim()).toBe('Shortcuts');
    expect(button(view).title).toBe(t('library.keys.tooltip'));
    button(view).focus();
    await view.click(button(view));
    const modal = dialog()!.closest<HTMLElement>('[role="dialog"]')!;
    expect(modal.querySelector('h2')!.textContent).toBe('Library shortcuts');
    await view.click(view.button('Close', modal));
    expect(dialog()).toBeNull();
    expect(document.activeElement).toBe(button(view));
  });

  it('does not open while the focus is in a text field, nor over a dialog, nor over a menu', async () => {
    const view = await render();
    const search = view.q<HTMLInputElement>('input.search')!;
    search.focus();
    await view.key(search, '?', { shiftKey: true });
    expect(dialog()).toBeNull();

    await view.key(focusCard(view), 'F2');
    await view.key(view.q('.rename-input'), '?', { shiftKey: true });
    expect(dialog()).toBeNull();
    await view.key(view.q('.rename-input'), 'Escape');

    await view.openMenu(view.titles()[0]!);
    await view.key(document.querySelector('[role="menuitem"]'), '?', { shiftKey: true });
    expect(dialog()).toBeNull();
    await view.key(document.querySelector('[role="menuitem"]'), 'Escape');

    await view.select(view.titles()[0]!);
    await view.key(document.body, 'p', { ctrlKey: true });
    expect(view.q('[data-dialog="print"]')).not.toBeNull();
    await view.key(document.activeElement, '?', { shiftKey: true });
    expect(dialog()).toBeNull();
  });

  it('holds the library’s keys back while it is open: nothing is selected, trashed or created under it', async () => {
    const view = await render();
    await view.key(document.body, 'a', { ctrlKey: true });
    await view.key(focusCard(view), '?', { shiftKey: true });
    const before = mockLibrary().notes.size;
    await view.key(document.activeElement, 'n', { ctrlKey: true });
    await view.key(document.body, 'Delete');
    await view.key(document.activeElement, '?', { shiftKey: true });
    expect(mockLibrary().notes.size).toBe(before);
    expect(cards(view)).toBe(3);
    expect(document.querySelectorAll('[data-dialog="library-shortcuts"]')).toHaveLength(1);
    // Escape closes the window alone: the selection under it stays.
    await view.key(document.activeElement, 'Escape');
    expect(dialog()).toBeNull();
    expect(selected(view)).toBe(3);
  });
});
