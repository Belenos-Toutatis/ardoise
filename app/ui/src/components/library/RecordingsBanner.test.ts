// @vitest-environment jsdom
/**
 * The library's list of recordings whose sound did not reach its notes: what they are, where, shown in the Explorer,
 * removed after a question, or not announced any more.
 */
import { mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api } from '../../lib/api';
import { setLocale } from '../../lib/i18n.svelte';
import { LibraryState } from '../../lib/library-state.svelte';
import { resetMockLibrary } from '../../lib/mock-data';
import { mockNarration, resetMockNarration } from '../../lib/mock-narration';
import type { KeptRecording } from '../../lib/video';
import RecordingsBanner from './RecordingsBanner.svelte';

const LIVE: KeptRecording = {
  file: '2026-12-14 101500 live.wav',
  path: 'C:\\demo\\narration-backup\\2026-12-14 101500 live.wav',
  origin: 'live',
  note: null,
  startedAt: new Date(2026, 11, 14, 10, 15).getTime(),
  durationMs: 52 * 60_000 + 7_000,
  cut: false,
};
const WRITING: KeptRecording = {
  file: 'Le circuit 2026-12-15 090000.opus',
  path: 'C:\\demo\\narration-backup\\Le circuit 2026-12-15 090000.opus',
  origin: 'writing',
  note: 'Le circuit',
  startedAt: new Date(2026, 11, 15, 9, 0).getTime(),
  durationMs: null,
  cut: true,
};

let cleanup: (() => void) | null = null;

beforeEach(() => {
  resetMockLibrary();
  resetMockNarration();
  setLocale('fr');
});

afterEach(() => {
  cleanup?.();
  cleanup = null;
  vi.restoreAllMocks();
});

async function render() {
  const lib = new LibraryState();
  const stop = lib.start();
  const target = document.createElement('div');
  document.body.append(target);
  const component = mount(RecordingsBanner, { target, props: { lib } });
  cleanup = () => {
    unmount(component);
    stop();
    target.remove();
  };
  await vi.waitFor(() => expect(lib.listing).not.toBeNull());
  await tick();
  const banner = () => target.querySelector<HTMLElement>('[data-slot="recordings-banner"]');
  const row = (file: string) => banner()?.querySelector<HTMLElement>(`[data-recording="${file}"]`) ?? null;
  const action = (name: string, file: string) => row(file)?.querySelector<HTMLButtonElement>(`[data-action="${name}"]`) ?? null;
  return { lib, banner, row, action };
}

describe('recordings that did not reach their note', () => {
  it('shows nothing without any', async () => {
    const view = await render();
    expect(view.banner()).toBeNull();
  });

  it('says what each is, how long, and where', async () => {
    mockNarration.kept = [WRITING, LIVE];
    const view = await render();
    await vi.waitFor(() => expect(view.banner()).toBeTruthy());
    expect(view.banner()!.textContent).toContain("Enregistrements du micro qui n'ont pas entièrement rejoint leurs notes : 2");
    const live = view.row(LIVE.file)!.textContent!;
    expect(live).toContain('Mode direct');
    expect(live).toContain('14 décembre 2026');
    expect(live).toContain('durée 52:07');
    expect(live).toContain(LIVE.path);
    const writing = view.row(WRITING.file)!.textContent!;
    expect(writing).toContain('Note « Le circuit »');
    expect(writing).not.toContain('durée');
    expect(writing).toContain("Ce fichier n'a que le début de l'enregistrement");
    expect(live).not.toContain('que le début');
  });

  it('shows the file in the Explorer, and says when it cannot', async () => {
    mockNarration.kept = [LIVE];
    const view = await render();
    await vi.waitFor(() => expect(view.banner()).toBeTruthy());
    view.action('recording-show', LIVE.file)!.click();
    await vi.waitFor(() => expect(mockNarration.shown).toEqual([LIVE.file]));
    expect(view.banner()).toBeTruthy();
    vi.spyOn(api, 'keptRecordingShow').mockRejectedValueOnce({ code: 'keptRecordingFailed', message: 'accès refusé' });
    await vi.waitFor(() => expect(view.action('recording-show', LIVE.file)!.disabled).toBe(false));
    view.action('recording-show', LIVE.file)!.click();
    await vi.waitFor(() => expect(view.banner()!.querySelector('[role="alert"]')?.textContent).toContain('accès refusé'));
  });

  it('removes a file only after a question', async () => {
    mockNarration.kept = [WRITING, LIVE];
    const settle = vi.spyOn(api, 'keptRecordingSettle');
    const view = await render();
    await vi.waitFor(() => expect(view.banner()).toBeTruthy());
    view.action('recording-delete', LIVE.file)!.click();
    await tick();
    expect(view.row(LIVE.file)!.textContent).toContain('Supprimer définitivement cet enregistrement ?');
    expect(settle).not.toHaveBeenCalled();
    view.action('recording-delete-yes', LIVE.file)!.click();
    await vi.waitFor(() => expect(view.row(LIVE.file)).toBeNull());
    expect(settle).toHaveBeenCalledWith(LIVE.file, 'delete');
    expect(view.row(WRITING.file)).not.toBeNull();
  });

  it('says that the only recording could not be removed, even when it is not listed any more', async () => {
    mockNarration.kept = [LIVE];
    vi.spyOn(api, 'keptRecordingSettle').mockImplementationOnce(async () => {
      mockNarration.kept = [];
      throw { code: 'keptRecordingFailed', message: 'fichier ouvert' };
    });
    const view = await render();
    await vi.waitFor(() => expect(view.banner()).toBeTruthy());
    view.action('recording-delete', LIVE.file)!.click();
    await tick();
    view.action('recording-delete-yes', LIVE.file)!.click();
    await vi.waitFor(() => expect(view.row(LIVE.file)).toBeNull());
    expect(view.banner()!.querySelector('[role="alert"]')!.textContent).toContain('fichier ouvert');
    view.banner()!.querySelector<HTMLButtonElement>('[data-action="recording-error-dismiss"]')!.click();
    await vi.waitFor(() => expect(view.banner()).toBeNull());
  });

  it('stops announcing one that stays', async () => {
    mockNarration.kept = [LIVE];
    const settle = vi.spyOn(api, 'keptRecordingSettle');
    const view = await render();
    await vi.waitFor(() => expect(view.banner()).toBeTruthy());
    view.action('recording-keep', LIVE.file)!.click();
    await vi.waitFor(() => expect(view.banner()).toBeNull());
    expect(settle).toHaveBeenCalledWith(LIVE.file, 'keep');
  });

  it('looks again when the library is read again', async () => {
    const view = await render();
    expect(view.banner()).toBeNull();
    mockNarration.kept = [LIVE];
    await view.lib.refresh();
    await vi.waitFor(() => expect(view.banner()).toBeTruthy());
  });
});
