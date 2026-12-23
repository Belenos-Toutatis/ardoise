// @vitest-environment jsdom
/// <reference types="node" />
/**
 * What ends after the editor moved on: an image still being imported, a clipboard still being read, a save or a rename
 * still being written. None of it lands on another note, is lost without a word, or leaves in spite of « Rester ». And
 * what the keys of the clipboard must not do behind a dialog.
 */
import { mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api, type AppState } from '../../lib/api';
import { encodeStrokes } from '../../lib/editor/clipboard';
import type { WindowClose } from '../../lib/editor/window-close';
import { setLocale } from '../../lib/i18n.svelte';
import { mockLibrary, resetMockLibrary } from '../../lib/mock-data';
import EditorPagesHarness from './EditorPagesHarness.svelte';

vi.mock('../../lib/ink', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../lib/ink')>();
  const { readFileSync } = await import('node:fs');
  const { resolve } = await import('node:path');
  const ink = actual.instantiateInk(readFileSync(resolve(process.cwd(), 'ui/src/assets/ardoise_ink.wasm')));
  return { ...actual, loadInk: () => ink };
});

const app: AppState = {
  version: '0.1.0',
  machine: 'PC-TEST',
  settingsPath: 'C:\\Ardoise\\ardoise.toml',
  settingsError: null,
  language: 'auto',
  theme: 'system',
  library: 'C:\\demo\\Ardoise',
  systemLocale: 'fr-FR',
  selfTest: false,
  openDiagnostic: false,
  autoExport: { format: 'off', folder: 'Exports' },
  microphone: null,
  shapes: { tolerance: 3, minSizeMm: 10, snapAngle: true, snapAngleDeg: 4, snapRound: true, snapRoundPercent: 10 },
};

const PHYSICS = 'Cours de physique';
const SHOPPING = 'Liste de courses';
const PARENTS = 'Réunion parents';

type E2eWindow = { __ardoiseE2eOpenPath?: string };

let cleanup: (() => void) | null = null;

beforeEach(() => {
  resetMockLibrary();
  setLocale('fr');
});

afterEach(() => {
  cleanup?.();
  cleanup = null;
  delete (window as E2eWindow).__ardoiseE2eOpenPath;
  vi.restoreAllMocks();
});

function demoPath(title: string): string {
  const path = [...mockLibrary().notes.keys()].find((p) => p.includes(title));
  if (!path) throw new Error(`no demo note "${title}"`);
  return path;
}

/** `real`, whose answer waits for `release` (its result is asked for at once). */
function held<A extends unknown[], R>(real: (...args: A) => Promise<R>) {
  let release = () => {};
  const gate = new Promise<void>((resolve) => (release = resolve));
  let asked = 0;
  return {
    call: async (...args: A) => {
      asked += 1;
      await gate;
      return real(...args);
    },
    release: () => release(),
    asked: () => asked,
  };
}

async function render(open: string) {
  let guard: (() => boolean) | null = null;
  const destroy = vi.fn(async () => {});
  const windowClose: WindowClose = {
    subscribe: async (g) => {
      guard = g;
      return () => {};
    },
    destroy,
  };
  const target = document.createElement('div');
  document.body.append(target);
  const onclose = vi.fn();
  const path = demoPath(open);
  const component = mount(EditorPagesHarness, {
    target,
    props: { initial: path, pages: [PHYSICS, SHOPPING, PARENTS].map(demoPath), app, onclose, onsaved: vi.fn(), onpage: vi.fn(), windowClose },
  });
  const harness = component as unknown as { held(): string; setPath(next: string): void };
  cleanup = () => {
    unmount(component);
    target.remove();
  };
  const q = <T extends Element = HTMLElement>(selector: string) => target.querySelector<T>(selector);
  const button = (label: string) => {
    const found = [...document.querySelectorAll('button')].find((b) => b.textContent?.trim() === label || b.title === label);
    if (!found) throw new Error(`no button "${label}"`);
    return found;
  };
  const shown = async (title: string) => {
    await vi.waitFor(() => expect(q<HTMLInputElement>('.title-field input')!.value).toBe(title));
    await vi.waitFor(() => expect(q('svg.canvas')).toBeTruthy());
    await tick();
  };
  const client = (x: number, y: number) => {
    const [scale, vx, vy] = q('svg.canvas')!.getAttribute('data-view')!.split(' ').map(Number);
    return { clientX: x * scale + vx, clientY: y * scale + vy };
  };
  const tap = async (x: number, y: number) => {
    for (const type of ['pointerdown', 'pointerup']) {
      const event = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: type === 'pointerup' ? 0 : 1, ...client(x, y) });
      for (const [key, value] of Object.entries({ pointerId: 1, pressure: 0.5, pointerType: 'mouse' })) Object.defineProperty(event, key, { value });
      q('svg.canvas')!.dispatchEvent(event);
    }
    await tick();
    await tick();
  };
  const key = async (name: string, init: KeyboardEventInit = {}, on: EventTarget = window) => {
    on.dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true, ...init }));
    await tick();
  };
  /** The clipboard event the browser raises for Ctrl+C, X or V; what `text` holds is read, what is copied is given back. */
  const clipboard = async (type: 'copy' | 'cut' | 'paste', text = '') => {
    let copied: string | null = null;
    const event = new Event(type, { bubbles: true, cancelable: true });
    Object.defineProperty(event, 'clipboardData', { value: { getData: () => text, setData: (_: string, value: string) => (copied = value) } });
    window.dispatchEvent(event);
    await tick();
    return copied as string | null;
  };
  const type = async (selector: string, text: string) => {
    const field = q<HTMLTextAreaElement | HTMLInputElement>(selector)!;
    field.value = text;
    field.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText' }));
    await tick();
  };
  const strokes = () => target.querySelectorAll('g.ink path[data-stroke]').length;
  const dirty = () => q('.editor')!.getAttribute('data-dirty');
  const notice = () => q('.editor-notice')?.textContent ?? null;
  const image = () => q('[data-slot="background-image-name"]')?.textContent?.trim() ?? null;
  const back = () => [...target.querySelectorAll<HTMLButtonElement>('.editor-top button')].find((b) => b.title.startsWith('Revenir à la bibliothèque'))!;
  const dialog = () => document.querySelector('[role="alertdialog"]');
  await shown(open);
  return { path, target, harness, q, button, shown, tap, key, clipboard, type, strokes, dirty, notice, image, back, dialog, onclose, destroy, requestClose: () => guard?.() ?? false };
}

/** Chooses an image file whose import waits for `release`. */
async function importing(view: Awaited<ReturnType<typeof render>>, file = 'C:\\Photos\\tableau.jpg') {
  const stage = held(api.stageBackgroundImage);
  vi.spyOn(api, 'stageBackgroundImage').mockImplementation(stage.call);
  (window as E2eWindow).__ardoiseE2eOpenPath = file;
  view.button('Choisir un PDF ou une image…').click();
  await vi.waitFor(() => expect(stage.asked()).toBe(1));
  return stage;
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 30));

describe('an image whose import ends late', () => {
  it('is not put on the note opened meanwhile, and says so', async () => {
    const view = await render(SHOPPING);
    const stage = await importing(view);
    await view.key('ArrowRight', { altKey: true });
    await view.shown(PARENTS);
    stage.release();
    await vi.waitFor(() => expect(view.notice()).toContain('tableau.jpg'));
    expect(view.notice()).toContain("n'a pas été mis en fond");
    expect(view.image()).toBeNull();
    expect(view.dirty()).toBe('no');
    expect(mockLibrary().notes.get(view.path)!.note.backgroundImage).toBeUndefined();
  });

  it('says so as well when it ends while the other note is still loading', async () => {
    const view = await render(SHOPPING);
    const stage = await importing(view);
    const loading = held(api.openNote);
    vi.spyOn(api, 'openNote').mockImplementation(loading.call);
    await view.key('ArrowRight', { altKey: true });
    await vi.waitFor(() => expect(loading.asked()).toBe(1));
    stage.release();
    await vi.waitFor(() => expect(view.notice()).toContain('tableau.jpg'));
    loading.release();
    await view.shown(PARENTS);
    expect(view.image()).toBeNull();
    expect(view.dirty()).toBe('no');
  });

  it('changes nothing under a replay opened meanwhile, and says so', async () => {
    const view = await render(SHOPPING);
    const stage = await importing(view);
    await view.key('r');
    expect(view.q('.replay-bar')).toBeTruthy();
    stage.release();
    await vi.waitFor(() => expect(view.notice()).toContain('tableau.jpg'));
    expect(view.image()).toBeNull();
    expect(view.dirty()).toBe('no');
  });

  it('is kept when the text frame being typed meanwhile is left empty, and undone apart from what is typed', async () => {
    const view = await render(SHOPPING);
    const stage = await importing(view);
    view.button('Texte').click();
    await tick();
    await view.tap(6000, 9000);
    expect(view.q('[data-slot="text-field"]')).toBeTruthy();
    stage.release();
    await vi.waitFor(() => expect(view.image()).toContain('tableau.jpg'));
    // The typing goes on.
    expect(view.q('[data-slot="text-field"]')).toBeTruthy();
    await view.key('Escape', {}, view.q('[data-slot="text-field"]')!);
    expect(view.q('[data-slot="text-field"]')).toBeNull();
    expect(view.image()).toContain('tableau.jpg');
    // One step: the image.
    view.button('Annuler (Ctrl+Z)').click();
    await tick();
    expect(view.image()).toBeNull();
    expect(view.button('Annuler (Ctrl+Z)').disabled).toBe(true);
  });

  it('makes a step of its own before the text or the bookmark typed meanwhile', async () => {
    for (const [tool, field] of [
      ['Texte', '[data-slot="text-field"]'],
      ['Signet', '[data-slot="bookmark-field"]'],
    ]) {
      const view = await render(SHOPPING);
      const stage = await importing(view);
      view.button(tool).click();
      await tick();
      await view.tap(6000, 9000);
      await view.type(field, 'Avant');
      stage.release();
      await vi.waitFor(() => expect(view.image(), tool).toContain('tableau.jpg'));
      await view.type(field, 'Avant et après');
      await view.key('Escape', {}, view.q(field)!);
      const objects = () => view.target.querySelectorAll('g.ink [data-object]').length;
      expect(objects(), tool).toBe(1);
      view.button('Annuler (Ctrl+Z)').click();
      await tick();
      expect(objects(), tool).toBe(0);
      expect(view.image(), tool).toContain('tableau.jpg');
      view.button('Annuler (Ctrl+Z)').click();
      await tick();
      expect(view.image(), tool).toBeNull();
      cleanup?.();
      cleanup = null;
      vi.restoreAllMocks();
      resetMockLibrary();
    }
  });
});

describe('the clipboard', () => {
  it('does nothing to the page behind the print dialog', async () => {
    const view = await render(PHYSICS);
    await view.key('a', { ctrlKey: true });
    const copied = await view.clipboard('copy');
    expect(copied).toContain('ardoise-strokes');
    const before = view.strokes();
    await view.key('p', { ctrlKey: true });
    expect(view.q('[data-dialog="print"]')).toBeTruthy();
    expect(await view.clipboard('copy')).toBeNull();
    expect(await view.clipboard('cut')).toBeNull();
    await view.clipboard('paste', copied!);
    expect(view.strokes()).toBe(before);
    expect(view.dirty()).toBe('no');
  });

  it('pastes nothing on the note opened while it was read', async () => {
    const view = await render(SHOPPING);
    const text = encodeStrokes(mockLibrary().notes.get(view.path)!.note.strokes);
    const read = held(async () => text);
    Object.defineProperty(navigator, 'clipboard', { value: { readText: read.call, writeText: vi.fn() }, configurable: true });
    await view.key('a', { ctrlKey: true });
    view.button('Coller').click();
    await view.key('ArrowRight', { altKey: true });
    await view.shown(PARENTS);
    const before = view.strokes();
    read.release();
    await settle();
    expect(view.strokes()).toBe(before);
    expect(view.dirty()).toBe('no');
  });
});

describe('leaving', () => {
  const modify = async (view: Awaited<ReturnType<typeof render>>) => {
    view.button('Couleur').click();
    await tick();
    expect(view.dirty()).toBe('yes');
  };

  it('cannot be answered otherwise once the save it waits for runs', async () => {
    const view = await render(SHOPPING);
    const save = held(api.saveNote);
    vi.spyOn(api, 'saveNote').mockImplementation(save.call);
    await modify(view);
    view.back().click();
    await tick();
    view.button('Enregistrer et revenir').click();
    await vi.waitFor(() => expect(save.asked()).toBe(1));
    await tick();
    expect(view.button('Rester').disabled).toBe(true);
    expect(view.button('Revenir sans enregistrer').disabled).toBe(true);
    // Escape neither: the question stays until the save is over, then what was asked is done.
    await view.key('Escape', {}, document.activeElement ?? window);
    expect(view.dialog()).toBeTruthy();
    save.release();
    await vi.waitFor(() => expect(view.onclose).toHaveBeenCalledTimes(1));
  });

  it('goes back to the library after another note was opened in answer to a question the window had closed on', async () => {
    const view = await render(SHOPPING);
    await modify(view);
    await view.key('ArrowRight', { altKey: true });
    expect(view.button('Ouvrir sans enregistrer')).toBeTruthy();
    // The window is asked to close meanwhile: the last request is the one the question is about.
    expect(view.requestClose()).toBe(true);
    await tick();
    expect(view.button('Fermer sans enregistrer')).toBeTruthy();
    view.button('Rester').click();
    await tick();
    expect(view.dialog()).toBeNull();
    // Asked again, it opens the other note; the closing let go is not remembered there.
    await view.key('ArrowRight', { altKey: true });
    view.button('Ouvrir sans enregistrer').click();
    await view.shown(PARENTS);
    await modify(view);
    view.back().click();
    await tick();
    view.button('Revenir sans enregistrer').click();
    await vi.waitFor(() => expect(view.onclose).toHaveBeenCalledTimes(1));
    expect(view.destroy).not.toHaveBeenCalled();
  });

  it('follows the note of the library again when the window is asked to close over its question, then stays', async () => {
    const view = await render(SHOPPING);
    await modify(view);
    view.harness.setPath(demoPath(PARENTS));
    await tick();
    expect(view.button('Ouvrir sans enregistrer')).toBeTruthy();
    expect(view.requestClose()).toBe(true);
    await tick();
    view.button('Rester').click();
    await tick();
    expect(view.harness.held()).toBe(view.path);
  });

  it('keeps the window open when the rename it waits for fails, the error in view', async () => {
    const view = await render(SHOPPING);
    const rename = held(async () => Promise.reject({ code: 'libraryAccess', message: 'locked' }));
    vi.spyOn(api, 'retitleNote').mockImplementation(rename.call as never);
    await view.type('.title-field input', 'Autre titre');
    view.q<HTMLInputElement>('.title-field input')!.dispatchEvent(new FocusEvent('blur'));
    await vi.waitFor(() => expect(rename.asked()).toBe(1));
    expect(view.requestClose()).toBe(true);
    rename.release();
    await vi.waitFor(() => expect(view.q('.editor-banner[role="alert"]')).toBeTruthy());
    await settle();
    expect(view.destroy).not.toHaveBeenCalled();
    // The error read, the window closes.
    expect(view.requestClose()).toBe(false);
  });
});

describe('a save refused', () => {
  it('says what happened and one thing to do, in sentences', async () => {
    const texts = {
      fr: {
        noteConflict: "Vos modifications n'ont pas été enregistrées. Cette note a été modifiée ailleurs, sans doute sur un autre ordinateur",
        noteNotFound: "Vos modifications n'ont pas été enregistrées. Cette note n'est plus dans la bibliothèque",
      },
      en: {
        noteConflict: 'Your changes were not saved. This note was changed elsewhere, probably on another computer',
        noteNotFound: 'Your changes were not saved. This note is no longer in the library',
      },
    };
    for (const locale of ['fr', 'en'] as const) {
      for (const code of ['noteConflict', 'noteNotFound'] as const) {
        const view = await render(SHOPPING);
        await modifyWith(view);
        setLocale(locale);
        vi.spyOn(api, 'saveNote').mockRejectedValue({ code, message: 'stamp' });
        await view.key('s', { ctrlKey: true });
        await vi.waitFor(() => expect(view.q('.editor-banner[role="alert"]')).toBeTruthy());
        const banner = view.q('.editor-banner[role="alert"]')!;
        const said = [banner.querySelector('strong'), ...banner.querySelectorAll('p')].map((e) => e!.textContent!.trim());
        expect(said.join('. ').replace('..', '.')).toContain(texts[locale][code]);
        for (const sentence of said) expect(sentence.charAt(0), sentence).toBe(sentence.charAt(0).toLocaleUpperCase());
        expect(said.join(' ')).not.toContain('stamp');
        cleanup?.();
        cleanup = null;
        vi.restoreAllMocks();
        resetMockLibrary();
        setLocale('fr');
      }
    }
  });

  const modifyWith = async (view: Awaited<ReturnType<typeof render>>) => {
    view.button('Couleur').click();
    await tick();
  };
});
