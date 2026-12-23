// @vitest-environment jsdom
/**
 * The assistant opening a note from the library (`bridgeScreens.home`, SPEC's `open_note`): refused while any dialog is
 * open, as the assistant's guide promises, and the note opens as it is, not at the bookmark of the note before it. The
 * editor and the live view are stand-ins.
 */
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { answerBridge, bridgeScreens } from '../../lib/app-bridge.svelte';
import { mockLibrary, resetMockLibrary } from '../../lib/mock-data';
import { resetMockLive } from '../../lib/mock-live';
import { resetMockTablet } from '../../lib/mock-tablet';
import { share } from '../../lib/share-state.svelte';
import { tablet } from '../../lib/tablet-state.svelte';
import { renderHome, type Ui } from './library-test-helpers';

vi.mock('../editor/Editor.svelte', async () => ({ default: (await import('./ResumeEditorDouble.svelte')).default }));
vi.mock('../live/LiveView.svelte', async () => ({ default: (await import('./ResumeLiveDouble.svelte')).default }));

let ui: Ui | null = null;

beforeEach(() => {
  resetMockLibrary();
  resetMockLive();
  resetMockTablet();
  tablet.reset();
});

afterEach(() => {
  share.panelOpen = false;
  ui?.destroy();
  ui = null;
  vi.restoreAllMocks();
});

async function ready(): Promise<Ui> {
  ui = await renderHome('fr');
  await vi.waitFor(() => expect(tablet.status?.registered).toBeTruthy());
  return ui;
}

const pathOf = (title: string) => [...mockLibrary().notes].find(([, s]) => s.note.title === title)![0];
const editor = (view: Ui) => view.q('[data-double="editor"]');
/** Asks as the assistant does: refused with a sentence, or null. */
async function refusal(): Promise<string | null> {
  const answer = await answerBridge({ kind: 'openNote', path: pathOf('Liste de courses') });
  return 'error' in answer && answer.error ? answer.error.message : null;
}

describe('the assistant opens a note while a dialog is open', () => {
  const cases: [string, (view: Ui) => Promise<unknown>][] = [
    ['« Changer la date… »', (view) => view.choose('Réunion parents', 'Changer la date…')],
    ['« Étiquettes… »', (view) => view.choose('Réunion parents', 'Étiquettes…')],
    ['« Déplacer vers… »', (view) => view.choose('Réunion parents', 'Déplacer vers…')],
    [
      'the summary of a binder',
      async (view) => {
        await view.click(view.q('[data-binder="Classe"]'));
        await view.click(view.q('[data-action="binder-summary"]'));
      },
    ],
    [
      'a dialog of the settings panel',
      async (view) => {
        await view.click(view.button('Réglages'));
        await vi.waitFor(() => expect(view.q('[data-action="open-about"]')).not.toBeNull());
        await view.click(view.q('[data-action="open-about"]'));
      },
    ],
    [
      'the share panel',
      async () => {
        share.panelOpen = true;
        await tick();
      },
    ],
  ];

  it.each(cases)('is refused under %s', async (_name, open) => {
    const view = await ready();
    expect(bridgeScreens.home?.busy()).toBeNull();
    await open(view);
    await vi.waitFor(() => expect(document.querySelector('[role="dialog"], .share-panel')).not.toBeNull());
    expect(await refusal()).toContain('a dialog is open');
    expect(editor(view)).toBeNull();
  });
});

describe('a note opened after one opened at a bookmark', () => {
  const NOTE = 'Cours de physique';

  /** Opens the note at a bookmark of its binder's summary. */
  async function atBookmark(): Promise<Ui> {
    const note = mockLibrary().notes.get(pathOf(NOTE))!.note;
    note.objects = [
      { kind: 'bookmark', id: 'm-1', layer: 0, t: 0, x: 1000, y: 1000, scale: 1, quarterTurns: 0, width: 3000, height: 925, label: 'Corrigé' },
    ];
    const view = await ready();
    await view.click(view.q('[data-binder="Classe/3e B"]') ?? view.q('[data-binder="Classe"]'));
    await view.click(view.q('[data-action="binder-summary"]'));
    await view.click(document.querySelector('[data-bookmark-id="m-1"]'));
    await vi.waitFor(() => expect(editor(view)?.getAttribute('data-focus')).toBe('m-1'));
    return view;
  }

  it('by the assistant: opens at no bookmark', async () => {
    const view = await atBookmark();
    const next = pathOf('Liste de courses');
    await bridgeScreens.home!.openNote(next);
    expect(editor(view)?.getAttribute('data-path')).toBe(next);
    expect(editor(view)?.getAttribute('data-focus')).toBe('');
  });

  it('after live mode took the note: a new note opens at no bookmark', async () => {
    const view = await atBookmark();
    await view.click(view.q('[data-double-resume="editor"]'));
    await vi.waitFor(() => expect(view.q('[data-double="live"]')).not.toBeNull());
    await view.click(view.q('[data-double-close="live"]'));
    await view.key(document.body, 'n', { ctrlKey: true });
    await vi.waitFor(() => expect(editor(view)).not.toBeNull());
    expect(editor(view)?.getAttribute('data-focus')).toBe('');
  });
});
