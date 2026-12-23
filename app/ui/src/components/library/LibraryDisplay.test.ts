// @vitest-environment jsdom
// What the library must not leave unsaid: which untitled note a line is about, a title too long for its card, and the
// banners of an error or a notice while the grid is scrolled.
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api } from '../../lib/api';
import { formatDate, trashedName } from '../../lib/library-logic';
import { freshStamp, mockLibrary, resetMockLibrary } from '../../lib/mock-data';
import { resetMockDrafts, startNewMockSession } from '../../lib/mock-drafts';
import { renderHome, type Ui } from './library-test-helpers';

let ui: Ui | null = null;

beforeEach(() => {
  resetMockLibrary();
  resetMockDrafts();
});

afterEach(() => {
  ui?.destroy();
  ui = null;
  vi.restoreAllMocks();
});

/** Two untitled notes of the same day at the top of the library, as the tablet leaves them. */
function seedUntitled(): string[] {
  const library = mockLibrary();
  const model = [...library.notes.values()][0].note;
  return ['2026-11-12.ardoise', '2026-11-12 (2).ardoise'].map((name, i) => {
    const path = `${library.root}\\${name}`;
    const created = new Date(2026, 10, 12, 9 + i, 5).getTime();
    library.notes.set(path, {
      note: { ...structuredClone(model), id: `untitled-${i}`, title: '', created },
      stamp: freshStamp(),
      binder: '',
    });
    return path;
  });
}

describe('untitled notes', () => {
  it('go by their date in the trash, each by a name of its own', async () => {
    await api.trashNotes(seedUntitled());
    ui = await renderHome();
    await ui.click(ui.all('button').find((button) => button.textContent!.includes('Corbeille'))!);
    await vi.waitFor(() => expect(ui!.all('.trash-table tbody tr')).toHaveLength(2));
    const names = ui.all('.trash-table tbody th').map((cell) => cell.textContent!.trim());
    const day = formatDate(new Date(2026, 10, 12).getTime(), 'fr', false);
    expect(names.sort()).toEqual([day, `${day} (2)`]);

    const row = ui.all('.trash-table tbody tr').find((r) => r.textContent!.includes('(2)'))!;
    await ui.click(ui.button('Supprimer définitivement', row));
    expect(row.textContent).toContain(`Supprimer définitivement « ${day} (2) » ?`);
  });

  it('keep the name of their file in the trash when it holds no date', () => {
    const entry = { title: null, original: 'Classe/Schéma.ardoise' };
    expect(trashedName(entry, 'fr')).toBe('Schéma');
    expect(trashedName({ ...entry, title: ' Optique ' }, 'fr')).toBe('Optique');
    expect(trashedName({ title: '', original: 'Classe\\2026-13-45.ardoise' }, 'fr')).toBe('2026-13-45');
  });

  it('go by their date in the list of the drafts left behind', async () => {
    const paths = seedUntitled();
    for (const path of paths) {
      const { note, stamp } = mockLibrary().notes.get(path)!;
      await api.draftWrite({ path, noteId: note.id, note: { ...note, strokes: note.strokes.slice(1) }, baseStamp: stamp, imageKey: null });
    }
    startNewMockSession();
    ui = await renderHome('fr', 5);
    await vi.waitFor(() => expect(ui!.all('[data-draft]')).toHaveLength(2));
    const lines = ui.all('[data-draft]').map((line) => line.textContent!);
    for (const path of paths) {
      const date = formatDate(mockLibrary().notes.get(path)!.note.created, 'fr');
      expect(lines.some((line) => line.includes(date))).toBe(true);
    }
    expect(lines.join()).not.toContain('Note sans titre');
  });
});

it('shows the whole title of a card in a tooltip', async () => {
  ui = await renderHome();
  expect(ui.card('Cours de physique').querySelector('.card-title')!.getAttribute('title')).toBe('Cours de physique');
});

it('keeps an error and a notice in view while the grid is scrolled', async () => {
  ui = await renderHome();
  // Nothing is selected: printing only says so.
  await ui.key(document.body, 'p', { ctrlKey: true });
  expect(ui.q('.library-scroll > .library-banners > .banner.notice')).not.toBeNull();
  const css = readFileSync(resolve(process.cwd(), 'ui/src/app.css'), 'utf8');
  const rule = /\.library-banners \{([^}]*)\}/.exec(css)?.[1] ?? '';
  expect(rule).toContain('position: sticky');
  expect(rule).toMatch(/top: /);
});

it('says « de cette note » over the tags of a single note', async () => {
  ui = await renderHome();
  await ui.choose('Cours de physique', 'Étiquettes…');
  await vi.waitFor(() => expect(ui!.q('[data-dialog="tags"] .mini-heading')?.textContent).toBe('Étiquettes de cette note'));
});
