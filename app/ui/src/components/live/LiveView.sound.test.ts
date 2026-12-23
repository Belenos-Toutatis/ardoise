// @vitest-environment jsdom
/// <reference types="node" />
// The sound of a lesson takes a minute or two to reach its notes: every way out of live mode waits for it, whoever
// stopped the recording, and the window asked to close ends the session first. A microphone that dies is said on
// whatever tab is open, and what became of the sound of the session before is said when a new one starts.
import { mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api, type AppState } from '../../lib/api';
import { setLocale } from '../../lib/i18n.svelte';
import { FakeContext } from '../../lib/live-fake-canvas';
import { resetMockLibrary } from '../../lib/mock-data';
import { mockLiveConfig, resetMockLive } from '../../lib/mock-live';
import { mockNarration, resetMockNarration } from '../../lib/mock-narration';
import { resetMockTablet } from '../../lib/mock-tablet';
import { tablet } from '../../lib/tablet-state.svelte';
import type { NarrationSaved } from '../../lib/video';
import LiveView from './LiveView.svelte';

// The real stroke geometry, instantiated from the module's bytes (jsdom cannot fetch it).
vi.mock('../../lib/ink', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../lib/ink')>();
  const { readFileSync } = await import('node:fs');
  const { resolve } = await import('node:path');
  // Tests run from `app/` (the Vite root).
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

let cleanup: (() => void) | null = null;

beforeEach(() => {
  resetMockLive();
  resetMockTablet();
  resetMockNarration();
  resetMockLibrary();
  tablet.reset();
  setLocale('fr');
  // jsdom has no canvas: every canvas draws on a recording fake.
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => new FakeContext() as unknown as RenderingContext);
  mockLiveConfig.pen = false;
  mockLiveConfig.waitMs = 30;
});

afterEach(() => {
  cleanup?.();
  cleanup = null;
  resetMockLive();
  vi.useRealTimers();
  vi.restoreAllMocks();
});


/** Stands in for the window: `ask` is its X; `destroy` closes it. */
function fakeWindow() {
  const guards = new Set<() => boolean>();
  const destroy = vi.fn(async () => {});
  return {
    destroy,
    windowClose: {
      subscribe: (guard: () => boolean) => {
        guards.add(guard);
        return Promise.resolve(() => void guards.delete(guard));
      },
      destroy,
    },
    guards,
    /** Whether the close is held back. */
    ask: () => [...guards].some((guard) => guard()),
  };
}

function render(resume: string | null = null) {
  const target = document.createElement('div');
  document.body.append(target);
  const onclose = vi.fn();
  const win = fakeWindow();
  const component = mount(LiveView, { target, props: { app, onclose, resume, windowClose: win.windowClose } });
  cleanup = () => {
    unmount(component);
    target.remove();
  };
  const root = () => target.querySelector<HTMLElement>('.live-view')!;
  const action = (name: string) => target.querySelector<HTMLButtonElement>(`button[data-action="${name}"]`);
  const slot = (name: string) => target.querySelector<HTMLElement>(`[data-slot="${name}"]`);
  return { target, onclose, win, root, action, slot };
}

type View = ReturnType<typeof render>;

async function recording(): Promise<View> {
  const view = render();
  await vi.waitFor(() => expect(view.root().dataset.state).toBe('live'));
  await record(view);
  return view;
}

async function record(view: View) {
  view.target.querySelector<HTMLButtonElement>('[role="tab"][data-tab="sound"]')?.click();
  await vi.waitFor(() => expect(view.action('narration-open')).toBeTruthy());
  view.action('narration-open')!.click();
  await vi.waitFor(() => expect(view.action('narration-start')).toBeTruthy());
  view.action('narration-start')!.click();
  await vi.waitFor(() => expect(view.action('narration-stop')).toBeTruthy());
}

const SAVED: NarrationSaved = { stamp: null, durationMs: 3_000_000, pages: 2 };

/** `narration_stop` takes as long as the test wants. */
function slowStop() {
  const real = api.narrationStop;
  let end!: (failure?: { code: string; message: string }) => void;
  const gate = new Promise<{ code: string; message: string } | undefined>((resolve) => (end = resolve));
  const stop = vi.spyOn(api, 'narrationStop').mockImplementationOnce(async (...args) => {
    const failure = await gate;
    await real(...args);
    if (failure) throw failure;
    return SAVED;
  });
  return { stop, end };
}

describe('the sound of a lesson on its way to its notes', () => {
  it('is waited for by « Finish » when the Sound panel stopped the recording, and the view says so', async () => {
    const view = await recording();
    const { stop, end } = slowStop();
    const over = vi.spyOn(api, 'liveStop');
    view.action('narration-stop')!.click();
    await vi.waitFor(() => expect(stop).toHaveBeenCalledOnce());
    view.action('stop-live')!.click();
    await vi.waitFor(() => expect(view.slot('saving-sound')).not.toBeNull(), { timeout: 3000 });
    expect(view.slot('saving-sound')!.textContent).toContain('Le son de la séance rejoint ses notes. Pour une longue leçon');
    expect(view.action('close-now')).toBeNull();
    expect(over).not.toHaveBeenCalled();
    expect(view.onclose).not.toHaveBeenCalled();
    end();
    await vi.waitFor(() => expect(view.onclose).toHaveBeenCalledOnce());
    expect(over).toHaveBeenCalledOnce();
    expect(stop).toHaveBeenCalledOnce();
  });

  it('holds the window back: the session ends, then the window closes', async () => {
    const view = await recording();
    const { stop, end } = slowStop();
    expect(view.win.ask()).toBe(true);
    await vi.waitFor(() => expect(stop).toHaveBeenCalledWith(true, null, null, null));
    await vi.waitFor(() => expect(view.slot('saving-sound')?.textContent).toContain('puis Ardoise se ferme'));
    // Asked again: once is enough.
    expect(view.win.ask()).toBe(true);
    expect(view.win.destroy).not.toHaveBeenCalled();
    end();
    await vi.waitFor(() => expect(view.win.destroy).toHaveBeenCalledOnce());
    expect(stop).toHaveBeenCalledOnce();
    expect(view.onclose).not.toHaveBeenCalled();
  });

  it('says that the pages are being saved once their sound is, before the window closes', async () => {
    const view = await recording();
    let over!: () => void;
    const real = api.liveStop;
    vi.spyOn(api, 'liveStop').mockImplementationOnce(async () => {
      await new Promise<void>((resolve) => (over = resolve));
      return real();
    });
    expect(view.win.ask()).toBe(true);
    await vi.waitFor(() => expect(view.slot('saving-sound')?.textContent).toContain("Les pages de la séance s'enregistrent, puis Ardoise se ferme"));
    over();
    await vi.waitFor(() => expect(view.win.destroy).toHaveBeenCalledOnce());
  });

  it('keeps the window open to say that some of the sound is lost', async () => {
    const view = await recording();
    vi.spyOn(api, 'narrationStop').mockResolvedValueOnce({ ...SAVED, leftOutMs: 900_000 });
    expect(view.win.ask()).toBe(true);
    await vi.waitFor(() => expect(view.slot('narration-not-added')?.textContent).toContain("n'a pas pu être gardé"));
    expect(view.win.destroy).not.toHaveBeenCalled();
    expect(view.win.ask()).toBe(false);
  });

  it('closes the window at once when the user prefers', async () => {
    const view = await recording();
    slowStop();
    expect(view.win.ask()).toBe(true);
    await vi.waitFor(() => expect(view.action('close-now')).toBeTruthy());
    view.action('close-now')!.click();
    expect(view.win.destroy).toHaveBeenCalledOnce();
  });

  it('keeps the window open on a failure, and closes it when asked again', async () => {
    const view = await recording();
    const { end } = slowStop();
    expect(view.win.ask()).toBe(true);
    end({ code: 'narrationSessionGone', message: 'gone' });
    await vi.waitFor(() => expect(view.target.textContent).toContain('Une autre séance de mode direct a remplacé'));
    expect(view.win.destroy).not.toHaveBeenCalled();
    expect(view.slot('saving-sound')).toBeNull();
    expect(view.win.ask()).toBe(false);
  });

  it('keeps the window open when the last write has something to say', async () => {
    const view = await recording();
    const real = api.liveStop;
    vi.spyOn(api, 'liveStop').mockImplementationOnce(async () => ({
      ...(await real()),
      narration: { code: 'narrationNoPage', message: 'C:\\demo\\son.wav' },
    }));
    expect(view.win.ask()).toBe(true);
    await vi.waitFor(() => expect(view.slot('narration-not-added')).not.toBeNull());
    expect(view.slot('narration-not-added')!.textContent).toContain('il est gardé dans C:\\demo\\son.wav');
    expect(view.win.destroy).not.toHaveBeenCalled();
    expect(view.win.ask()).toBe(false);
  });

  it('lets the window close while no sound is recorded, and stops guarding it once the view is gone', async () => {
    const view = render();
    await vi.waitFor(() => expect(view.root().dataset.state).toBe('live'));
    await vi.waitFor(() => expect(view.win.guards.size).toBe(1));
    expect(view.win.ask()).toBe(false);
    cleanup?.();
    cleanup = null;
    expect(view.win.guards.size).toBe(0);
  });

  it('says that a sound no page could take is in its file', async () => {
    const view = await recording();
    vi.spyOn(api, 'narrationStop').mockResolvedValueOnce({ ...SAVED, pages: 0, kept: 'C:\\demo\\son.wav' });
    view.action('narration-stop')!.click();
    await vi.waitFor(() => expect(view.slot('narration-saved')?.textContent).toContain("n'a rejoint aucune note. L'enregistrement entier est gardé dans un fichier"));
  });
});

describe('a long talk over a page without ink', () => {
  const FILE = 'C:\\demo\\son.wav';

  it.each([
    ['fr', { kept: FILE }, "Narration enregistrée sur 2 pages. Le son des pages sans tracé (15:00) n'a rejoint aucune note. L'enregistrement entier est gardé dans un fichier"],
    ['fr', { kept: FILE, keptMs: 600_000 }, "n'a rejoint aucune note. Le disque n'a pu prendre que le début de l'enregistrement (10:00)"],
    ['fr', {}, "Le son des pages sans tracé (15:00) n'a rejoint aucune note et n'a pas pu être gardé."],
    ['en', { kept: FILE }, 'Narration saved on 2 pages. The sound of the pages without strokes (15:00) reached no note. The whole recording is kept in a file'],
    ['en', { kept: FILE, keptMs: 600_000 }, 'The disk could only take the beginning of the recording (10:00)'],
  ] as const)('is said with the page count, and what is kept of it (%s, %o)', async (locale, file, text) => {
    setLocale(locale);
    const view = await recording();
    vi.spyOn(api, 'narrationStop').mockResolvedValueOnce({ ...SAVED, leftOutMs: 900_000, ...file });
    view.action('narration-stop')!.click();
    await vi.waitFor(() => expect(view.slot('narration-saved')?.textContent).toContain(text));
  });

  it.each([
    [{ leftOutMs: 900_000 }, "Le son des pages sans tracé (15:00) n'a rejoint aucune note et n'a pas pu être gardé."],
    [{ leftOutMs: 900_000, kept: FILE, keptMs: 600_000 }, "Le disque n'a pu prendre que le début de l'enregistrement (10:00)"],
    [{ pages: 0 }, "Aucune page de la séance ne contient de tracé : la narration n'a pas été conservée."],
  ])('keeps the view open after « Terminer » when some of it is lost (%o)', async (saved, text) => {
    const view = await recording();
    vi.spyOn(api, 'narrationStop').mockResolvedValueOnce({ ...SAVED, ...saved });
    const over = vi.spyOn(api, 'liveStop');
    view.action('stop-live')!.click();
    await vi.waitFor(() => expect(view.slot('narration-not-added')?.textContent).toContain(text));
    expect(over).toHaveBeenCalledOnce();
    expect(view.onclose).not.toHaveBeenCalled();
    view.action('dismiss-narration-problem')!.click();
    await vi.waitFor(() => expect(view.onclose).toHaveBeenCalledOnce());
  });

  it('closes at once after « Terminer » when a file has it all: the library announces it', async () => {
    const view = await recording();
    vi.spyOn(api, 'narrationStop').mockResolvedValueOnce({ ...SAVED, leftOutMs: 900_000, kept: FILE });
    view.action('stop-live')!.click();
    await vi.waitFor(() => expect(view.onclose).toHaveBeenCalledOnce());
    expect(view.slot('narration-not-added')).toBeNull();
  });

  it('is told to the library when the view goes without « Terminer »', async () => {
    mockLiveConfig.resumeError = 'noteNotFound';
    const view = render('C:\\demo\\a.ardoise');
    await vi.waitFor(() => expect(view.slot('resume-failed')).not.toBeNull());
    await record(view);
    vi.spyOn(api, 'narrationStop').mockResolvedValueOnce({ ...SAVED, leftOutMs: 900_000 });
    view.action('resume-back')!.click();
    await vi.waitFor(() => expect(view.onclose).toHaveBeenCalledOnce());
    expect(view.onclose.mock.calls[0][0]).toContain("n'a pas pu être gardé");
  });
});

describe('the sound of the session before', () => {
  it('is said when it could not join its pages, once the new session starts', async () => {
    const real = api.liveStart;
    vi.spyOn(api, 'liveStart').mockImplementationOnce(async () => ({
      ...(await real()),
      previousNarration: { code: 'narrationUnreadable', message: 'C:\\demo\\son.ardoise' },
    }));
    const view = render();
    await vi.waitFor(() => expect(view.slot('previous-narration')).not.toBeNull());
    expect(view.slot('previous-narration')!.textContent).toContain('gardé à part, dans C:\\demo\\son.ardoise');
    await vi.waitFor(() => expect(view.root().dataset.state).toBe('live'));
    view.action('dismiss-previous-narration')!.click();
    await vi.waitFor(() => expect(view.slot('previous-narration')).toBeNull());
    expect(view.onclose).not.toHaveBeenCalled();
  });

  it('is waited for before the new session, which says so', async () => {
    mockNarration.saving = true;
    const real = api.liveStart;
    let go!: () => void;
    const gate = new Promise<void>((resolve) => (go = resolve));
    vi.spyOn(api, 'liveStart').mockImplementationOnce(async () => {
      await gate;
      return real();
    });
    const view = render();
    await vi.waitFor(() => expect(view.slot('saving-sound')?.textContent).toContain('le mode direct démarre juste après'));
    go();
    await vi.waitFor(() => expect(view.slot('saving-sound')).toBeNull());
  });
});

describe('a microphone that gives no sound during a recording', () => {
  const fails = (): void => {
    mockNarration.failure = 'device lost';
  };
  const sendsNothing = (): void => {
    mockNarration.noData = true;
  };

  it.each([
    ['fr', fails, 'Le micro a échoué : device lost'],
    ['fr', sendsNothing, 'Le micro ne transmet rien.'],
    ['en', sendsNothing, 'The microphone sends nothing.'],
  ] as const)('is said on whatever tab is open (%s)', async (locale, dies, text) => {
    setLocale(locale);
    const view = await recording();
    const tab = (name: string) => view.target.querySelector<HTMLButtonElement>(`[role="tab"][data-tab="${name}"]`)!;
    expect(tab('sound').dataset.dot).toBe('rec');
    tab('layers').click();
    dies();
    await vi.waitFor(() => expect(view.slot('microphone-problem')).not.toBeNull());
    expect(view.slot('microphone-problem')!.textContent).toContain(text);
    expect(tab('sound').dataset.dot).toBe('fault');
    // Read once; back to work, then dead again: said again.
    view.slot('microphone-problem')!.querySelector('button')!.click();
    await vi.waitFor(() => expect(view.slot('microphone-problem')).toBeNull());
    mockNarration.failure = null;
    mockNarration.noData = false;
    await vi.waitFor(() => expect(tab('sound').dataset.dot).toBe('rec'));
    dies();
    await vi.waitFor(() => expect(view.slot('microphone-problem')).not.toBeNull());
  });
});
