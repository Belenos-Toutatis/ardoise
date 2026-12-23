// @vitest-environment jsdom
// The focus around the side panels and the questions asked in place: it goes in, Escape answers, it comes back.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api } from '../../lib/api';
import { mockLibrary, resetMockLibrary } from '../../lib/mock-data';
import { renderHome, type Ui } from './library-test-helpers';

let ui: Ui | null = null;

beforeEach(() => resetMockLibrary());

afterEach(() => {
  ui?.destroy();
  ui = null;
  delete (Element.prototype as Partial<Element>).scrollIntoView;
  vi.restoreAllMocks();
});

const active = () => document.activeElement as HTMLElement;
const escape = () => active().dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));

/** A click as the keyboard or a mouse makes it: the button has the focus first. */
async function press(view: Ui, el: HTMLElement) {
  el.focus();
  await view.click(el);
}

describe('the settings panel', () => {
  it('takes the focus when it opens, and gives it back on Escape', async () => {
    ui = await renderHome();
    const opener = [...ui.target.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Réglages')!;
    await press(ui, opener);
    expect(active().textContent?.trim()).toBe('Fermer');
    expect(active().closest('aside')).not.toBeNull();
    escape();
    await ui.settle();
    expect(ui.q('aside.panel')).toBeNull();
    expect(active()).toBe(opener);
  });
});

describe('questions asked in place', () => {
  it('« Supprimer définitivement » starts on « Annuler », Escape gives the button back', async () => {
    const [path] = mockLibrary().notes.keys();
    await api.trashNotes([path]);
    ui = await renderHome('fr', 2);
    await ui.click(ui.q('[data-view="trash"]'));
    const purge = () => ui!.button('Supprimer définitivement', ui!.q('.trash-table')!);
    await press(ui, purge());
    expect(active().textContent?.trim()).toBe('Annuler');
    escape();
    await ui.settle();
    expect(ui.q('.trash-table')!.textContent).not.toContain('« ');
    expect(active()).toBe(purge());

    const empty = () => ui!.button('Vider la corbeille');
    await press(ui, empty());
    expect(active().textContent?.trim()).toBe('Annuler');
    await ui.click(active());
    expect(active()).toBe(empty());
  });

  it('the deletion of a binder is brought into view, on « Annuler »', async () => {
    const shown: Element[] = [];
    Element.prototype.scrollIntoView = function (this: Element) {
      shown.push(this);
    };
    ui = await renderHome();
    const button = ui.q('[data-binder="Perso"]')!.parentElement!.querySelector<HTMLElement>('.binder-menu button')!;
    await press(ui, button);
    await ui.click(ui.button('Supprimer…', document.querySelector('[role="menu"]')!));
    expect(shown).toContain(ui.q('.binder-confirm'));
    expect(active().textContent?.trim()).toBe('Annuler');
    escape();
    await ui.settle();
    expect(ui.q('.binder-confirm')).toBeNull();
    // To the binder's row.
    expect(active()).toBe(ui.q('[data-binder="Perso"]'));
  });
});
