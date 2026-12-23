// @vitest-environment jsdom
import { mount, tick, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api } from '../../lib/api';
import { setLocale } from '../../lib/i18n.svelte';
import { mockLibrary, resetMockLibrary } from '../../lib/mock-data';
import { mockTablet, mockTabletPatch, resetMockTablet } from '../../lib/mock-tablet';
import { tablet } from '../../lib/tablet-state.svelte';
import TabletPanel from './TabletPanel.svelte';

let cleanup: (() => void) | null = null;

beforeEach(() => {
  vi.useFakeTimers();
  resetMockLibrary();
  resetMockTablet();
  tablet.reset();
  mockTablet.inRange = true;
});

afterEach(() => {
  cleanup?.();
  cleanup = null;
  vi.restoreAllMocks();
  resetMockTablet();
  vi.useRealTimers();
});

async function settle() {
  for (let i = 0; i < 3; i++) {
    await vi.advanceTimersByTimeAsync(0);
    await tick();
  }
}

const beat = async (beats = 1) => {
  await vi.advanceTimersByTimeAsync(Math.round(beats * mockTablet.stepMs));
  await settle();
};

interface Options {
  locale?: 'fr' | 'en';
  /** Keep the tablet from syncing by itself. */
  manual?: boolean;
  /** Wait for the connection. */
  connect?: boolean;
  forget?: boolean;
}

async function render({ locale = 'fr', manual = true, connect = true, forget = false }: Options = {}) {
  setLocale(locale);
  if (forget) await api.forgetTablet();
  if (manual) await api.tabletSetOptions({ autoSync: false, deleteAfterImport: true, orientation: 'landscape', boardPosition: 'buttonsBottom', button: 'newPage' });
  tablet.start();
  await settle();
  const handlers = { onclose: vi.fn(), onlive: vi.fn(), ontest: vi.fn() };
  const target = document.createElement('div');
  document.body.append(target);
  const component = mount(TabletPanel, { target, props: handlers });
  cleanup = () => {
    unmount(component);
    target.remove();
  };
  if (connect && !forget) await beat(1.5);
  await settle();
  const q = <T extends Element = HTMLElement>(selector: string) => target.querySelector<T>(selector);
  const action = (name: string) => q<HTMLButtonElement>(`button[data-action="${name}"]`);
  const click = async (el: Element | null) => {
    if (!el) throw new Error('no such element');
    (el as HTMLElement).click();
    await settle();
  };
  const type = async (input: HTMLInputElement, value: string) => {
    input.value = value;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    await settle();
  };
  return { target, q, action, click, type, ...handlers };
}

/** The number of pages the card says are in the tablet's memory. */
const pagesInMemory = (q: (selector: string) => Element | null) => q('[data-slot="stored-pages"]')!.getAttribute('data-count');

describe('tablet panel: information', () => {
  it('shows the connected tablet on the first tab: name, state, battery, pages in memory', async () => {
    const { target, q } = await render();
    expect(q('.tablet-panel')).not.toBeNull();
    expect(q('[data-slot="tablet-title"]')!.textContent).toBe('Utiliser');
    const card = q('[aria-labelledby="tablet-info"]')!;
    expect(card.getAttribute('data-kind')).toBe('slate');
    expect(card.querySelector('[data-slot="state"]')!.textContent).toContain('Connectée');
    expect(card.querySelector('[data-slot="name"]')!.textContent).toBe('Bamboo Slate');
    expect(card.querySelector('.battery')!.textContent).toContain('87 %');
    expect(card.querySelector('[data-slot="stored-pages"]')!.textContent).toBe('3 pages en mémoire');
    expect(card.querySelector('.orientation-icon')).not.toBeNull();
    expect(card.querySelector('.board-drawing')).toBeNull();
    expect(target.textContent).not.toContain("n'a pas encore été lue");
  });

  it('shows everything the tablet reported on the Tablets tab', async () => {
    const { q } = await render();
    const slate = q('[data-slot="known-tablet"][data-kind="slate"]')!;
    expect(slate.getAttribute('data-connected')).toBe('true');
    expect(slate.textContent).toContain('Bamboo Slate');
    expect(slate.textContent).toContain('Connectée');
    expect(slate.querySelector('.battery')!.textContent).toContain('87 %');
    expect(slate.querySelector('[data-slot="known-firmware"]')!.textContent).toBe('B160805A-C170704A');
    expect(slate.querySelector('[data-slot="known-pages"]')!.textContent).toBe('3');
    expect(slate.textContent).toContain('Bamboo Slate A4');
    expect(slate.textContent).toContain('297 × 216 mm');
    expect(slate.textContent).toMatch(/2026/);
    expect(q('[data-slot="known-not-read"]')).toBeNull();
    expect(slate.querySelector('[data-slot="board-clock"]')).toBeNull();
  });

  it('shows that nothing was read yet while the tablet is out of range', async () => {
    mockTablet.inRange = false;
    const { q } = await render({ connect: false });
    const card = q('[aria-labelledby="tablet-info"]')!;
    expect(card.textContent).toContain('Recherche de la tablette…');
    expect(q('[data-slot="hint"]')!.textContent).toContain('Appuyez brièvement sur le bouton');
    expect(card.querySelector('.battery')).toBeNull();
    expect(q('[data-slot="stored-pages"]')).toBeNull();
    // Even then, its name and size are those of the registration.
    expect(card.querySelector('[data-slot="name"]')!.textContent).toBe('Bamboo Slate');
    expect(q('[data-slot="known-not-read"]')!.textContent).toContain("n'a pas encore été lue");
    const slate = q('[data-slot="known-tablet"][data-kind="slate"]')!;
    expect(slate.textContent).toContain('297 × 216 mm');
    expect(slate.querySelector('.battery')).toBeNull();
  });

  it('shows the battery charging', async () => {
    const { q } = await render();
    mockTabletPatch({ device: { ...tablet.status!.device!, charging: true } });
    await settle();
    expect(q('.battery')!.getAttribute('aria-label')).toBe('Batterie 87 %, en charge');
  });

  it('says it is a simulated tablet only when it is', async () => {
    const { q } = await render();
    expect(q('[data-slot="simulated"]')!.textContent).toContain('Tablette simulée');
    mockTabletPatch({ simulated: false });
    await settle();
    expect(q('[data-slot="simulated"]')).toBeNull();
    expect(q('button[data-action="sim-press"]')).toBeNull();
  });

  it('closes and opens the tablet test', async () => {
    const { action, click, onclose, ontest, target } = await render();
    await click(action('test'));
    expect(ontest).toHaveBeenCalledOnce();
    const close = [...target.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Fermer')!;
    await click(close);
    expect(onclose).toHaveBeenCalledOnce();
  });

  it('shows the service error in words, and the way forward', async () => {
    const { q } = await render();
    mockTabletPatch({ connection: 'unavailable', error: { code: 'bluetoothOff', message: '' } });
    await settle();
    expect(q('[data-slot="tablet-error"]')!.textContent).toContain('Le Bluetooth est désactivé : activez-le dans les paramètres de Windows');
    expect(q('[data-slot="state"]')!.textContent).toContain('Indisponible');
  });
});

describe('tablet panel: sync', () => {
  it('syncs on demand with a progress and a result', async () => {
    const { q, action, click } = await render();
    expect(q('[data-slot="last-sync"]')!.textContent).toContain("Aucune synchronisation depuis le lancement d'Ardoise");
    expect(action('sync')!.disabled).toBe(false);
    await click(action('sync'));

    expect(action('sync')).toBeNull();
    const progress = q('[data-slot="sync-progress"]')!;
    expect(progress.textContent).toContain('Page 1 sur 3');
    expect(progress.querySelector<HTMLProgressElement>('progress')!.max).toBe(3);
    expect(action('cancel-sync')).not.toBeNull();
    expect(action('live')!.disabled).toBe(true);
    await beat(0.6);
    expect(q('[data-slot="sync-progress"]')!.textContent).toContain('Page 2 sur 3');

    await beat(2);
    expect(action('sync')).not.toBeNull();
    expect(q('[data-slot="sync-progress"]')).toBeNull();
    const last = q('[data-slot="last-sync"]')!.textContent!;
    expect(last).toContain('Dernière synchronisation');
    expect(last).toContain('3 notes enregistrées.');
    expect(last).toContain('3 pages effacées de la tablette.');
    expect(pagesInMemory(q)).toBe('0');
    expect(mockLibrary().notes.size).toBe(6);
    expect(action('live')!.disabled).toBe(false);
  });

  it('cancels the sync between two pages', async () => {
    const { q, action, click } = await render();
    await click(action('sync'));
    await beat(0.7);
    await click(action('cancel-sync'));
    await beat(2);
    const last = q('[data-slot="last-sync"]')!.textContent!;
    expect(last).toContain('2 notes enregistrées.');
    expect(last).toContain('2 pages effacées de la tablette.');
    expect(pagesInMemory(q)).toBe('1');
  });

  it('words one page, and no page', async () => {
    const { q } = await render();
    mockTabletPatch({ lastSync: { at: Date.now(), saved: ['a'], deleted: 1, error: null } });
    await settle();
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('1 note enregistrée.');
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('1 page effacée de la tablette.');
    mockTabletPatch({ lastSync: { at: Date.now(), saved: [], deleted: 0, error: null } });
    await settle();
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('Aucune nouvelle page.');
    expect(q('[data-slot="last-sync"]')!.textContent).not.toContain('effacée');
  });

  it('shows a failed sync as a failure, even once the error banner is gone', async () => {
    const { q } = await render();
    // The first hardware session: the tablet refused the sync, nothing was downloaded.
    const refused = { code: 'syncRefused', message: 'the tablet refused the command (InvalidState)' };
    mockTabletPatch({ lastSync: { at: Date.now(), saved: [], deleted: 0, error: refused }, error: null });
    await settle();
    const last = q('[data-slot="last-sync"]')!;
    expect(last.getAttribute('data-failed')).toBe('true');
    expect(last.getAttribute('role')).toBe('alert');
    expect(last.textContent).toContain('a échoué');
    expect(last.textContent).toContain('la tablette a refusé la synchronisation (the tablet refused the command (InvalidState))');
    expect(last.textContent).toContain('Les pages non reçues restent sur la tablette');
    expect(last.textContent).not.toContain('Aucune nouvelle page.');
    // Some pages saved before the failure are said too.
    mockTabletPatch({
      lastSync: { at: Date.now(), saved: ['a'], deleted: 1, error: { code: 'libraryAccess', message: 'disk full' } },
    });
    await settle();
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('1 note enregistrée.');
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('disk full');
    // The next sync that works replaces it.
    mockTabletPatch({ lastSync: { at: Date.now(), saved: ['a', 'b'], deleted: 2, error: null } });
    await settle();
    expect(q('[data-slot="last-sync"]')!.getAttribute('data-failed')).toBeNull();
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('2 notes enregistrées.');
  });

  it('promises another try only when one comes by itself: the automatic sync, or a sync that still waits', async () => {
    const { q } = await render();
    const kept = () => q('[data-slot="last-sync"]')!.textContent!.replaceAll('\u00a0', ' ');
    const options = { ...tablet.status!.options };
    const failed = (code: string) => ({ at: Date.now(), saved: [], deleted: 0, error: { code, message: 'disk full' } });
    // The automatic sync is off, the link is up: nothing asks for the pages again.
    mockTabletPatch({ options: { ...options, autoSync: false }, pending: null, lastSync: failed('libraryAccess') });
    await settle();
    expect(kept()).toContain('Les pages non reçues restent sur la tablette');
    expect(kept()).toContain('cliquez de nouveau sur « Synchroniser »');
    expect(kept()).not.toContain('réessaiera');
    // A lost link leaves the sync waiting for the tablet.
    mockTabletPatch({ connection: 'searching', pending: 'sync', lastSync: failed('tabletNotConnected') });
    await settle();
    expect(kept()).toContain('Ardoise réessaiera à la prochaine connexion');
    expect(kept()).not.toContain('cliquez de nouveau');
    mockTabletPatch({ options: { ...options, autoSync: true }, pending: null, lastSync: failed('libraryAccess') });
    await settle();
    expect(kept()).toContain('Ardoise réessaiera à la prochaine connexion');
  });

  it('says that a page could only be read in part, as what happened to a sync that did not fail', async () => {
    const { q } = await render();
    const partial = { code: 'pagePartial', message: '2026-11-24, 2026-11-24 (2)' };
    mockTabletPatch({ lastSync: { at: Date.now(), saved: ['a', 'b', 'c'], deleted: 3, error: partial }, error: partial });
    await settle();
    const last = q('[data-slot="last-sync"]')!;
    // Announced politely, once: not as an error of the panel too.
    expect(last.getAttribute('role')).toBe('status');
    expect(last.classList.contains('error')).toBe(false);
    expect(q('[data-slot="tablet-error"]')).toBeNull();
    expect(last.getAttribute('data-failed')).toBeNull();
    expect(last.getAttribute('data-partial')).toBe('true');
    const text = last.textContent!;
    expect(text).toContain('Dernière synchronisation :');
    expect(text).not.toContain('a échoué');
    expect(text).not.toContain('restent sur la tablette');
    expect(text).toContain('à vérifier : 2026-11-24, 2026-11-24 (2)');
    expect(text).toContain("rien n'est perdu");
    expect(text).toContain("« Revenir à l'original » (onglet « Page » de l'éditeur)");
    expect(text).toContain('_ardoise\\diagnostics');
    expect(text).toContain('3 notes enregistrées.');
    expect(text).toContain('3 pages effacées de la tablette.');
    // Nothing that would be false without deletion, or after a cancelled sync.
    expect(text).not.toContain('a continué');
  });

  it('says that the automatic export could not be written, as a notice of a sync that did not fail (Q28)', async () => {
    const { q } = await render();
    const failed = { notes: 2, path: 'Exports\\2026-11-26 Cours.pdf', reason: 'Accès refusé. (os error 5)' };
    mockTabletPatch({ lastSync: { at: Date.now(), saved: ['a', 'b', 'c'], deleted: 3, error: null, exportFailed: failed }, error: null });
    await settle();
    const notice = q('[data-slot="export-failed"]')!;
    expect(notice.getAttribute('role')).toBe('status');
    expect(notice.classList.contains('error')).toBe(false);
    expect(notice.getAttribute('data-count')).toBe('2');
    const text = notice.textContent!;
    expect(text).toContain('2 notes ont bien été importées');
    expect(text).toContain("leur export automatique n'a pas pu être écrit");
    expect(text).toContain('« Exports\\2026-11-26 Cours.pdf »');
    expect(text).toContain('Accès refusé. (os error 5)');
    expect(text).toContain('lecture seule');
    expect(text).toContain('_ardoise\\diagnostics\\autoexport.log');
    expect(text).not.toContain('a échoué');
    // The sync itself is said as a sync that worked, and nothing else is shown as an error.
    const last = q('[data-slot="last-sync"]')!;
    expect(last.getAttribute('data-failed')).toBeNull();
    expect(last.textContent).toContain('3 notes enregistrées.');
    expect(q('[data-slot="tablet-error"]')).toBeNull();
    expect(q('[role="alert"]')).toBeNull();

    // One note.
    mockTabletPatch({ lastSync: { at: Date.now(), saved: ['a'], deleted: 1, error: null, exportFailed: { ...failed, notes: 1 } } });
    await settle();
    expect(q('[data-slot="export-failed"]')!.textContent).toContain(
      "Une note a bien été importée, mais son export automatique n'a pas pu être écrit : « Exports\\2026-11-26 Cours.pdf » (Accès refusé. (os error 5))",
    );
    // A sync whose exports were all written says nothing of them.
    mockTabletPatch({ lastSync: { at: Date.now(), saved: ['a'], deleted: 1, error: null, exportFailed: null } });
    await settle();
    expect(q('[data-slot="export-failed"]')).toBeNull();
  });

  it('says a real failure of the sync first, then the automatic export that could not be written', async () => {
    const { q, target } = await render();
    const error = { code: 'libraryAccess', message: 'disk full' };
    const exportFailed = { notes: 1, path: 'Exports\\a.pdf', reason: 'Accès refusé. (os error 5)' };
    mockTabletPatch({ lastSync: { at: Date.now(), saved: ['a'], deleted: 1, error, exportFailed }, error });
    await settle();
    const last = q('[data-slot="last-sync"]')!;
    expect(last.getAttribute('data-failed')).toBe('true');
    expect(last.getAttribute('role')).toBe('alert');
    expect(last.textContent).toContain('a échoué');
    const notice = q('[data-slot="export-failed"]')!;
    expect(notice.getAttribute('role')).toBe('status');
    expect(notice.classList.contains('error')).toBe(false);
    // The failure comes first, in the panel's banner and in the last sync.
    const shown = [...target.querySelectorAll('[data-slot="tablet-error"], [data-slot="last-sync"], [data-slot="export-failed"]')];
    expect(shown.map((el) => el.getAttribute('data-slot'))).toEqual(['tablet-error', 'last-sync', 'export-failed']);
  });

  it('says the automatic export that could not be written at the end of a sync of the simulated tablet, in English too', async () => {
    mockTablet.exportFailure = { path: 'Exports\\2026-11-26.pdf', reason: 'Access is denied. (os error 5)' };
    const { q, action, click } = await render({ locale: 'en' });
    await click(action('sync'));
    await beat(3);
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('3 notes saved.');
    const text = q('[data-slot="export-failed"]')!.textContent!;
    expect(text).toContain('3 notes were imported, but their automatic export could not be written');
    expect(text).toContain('"Exports\\2026-11-26.pdf"');
    expect(text).toContain('Access is denied. (os error 5)');
  });

  it('says that a page cut short stays on the tablet', async () => {
    const { q } = await render();
    const cut = { code: 'pageCutShort', message: 'the tablet sent 300 of the 812 bytes of a page' };
    mockTabletPatch({ lastSync: { at: Date.now(), saved: ['a'], deleted: 1, error: cut }, error: cut });
    await settle();
    const last = q('[data-slot="last-sync"]')!;
    expect(last.getAttribute('data-failed')).toBe('true');
    expect(last.textContent).toContain("La Bamboo Slate a arrêté l'envoi d'une page avant la fin");
    expect(last.textContent).toContain("ni enregistrée ni effacée");
    expect(last.textContent).not.toContain('Xiaomi');
  });

  it('says that only the oldest page can be read when nothing is deleted', async () => {
    const { q, action, click } = await render();
    await api.tabletSetOptions({ autoSync: false, deleteAfterImport: false, orientation: 'landscape', boardPosition: 'buttonsBottom', button: 'newPage' });
    await settle();
    // Before any sync, nothing was read: no message yet.
    expect(q('[data-slot="pages-waiting"]')).toBeNull();

    await click(action('sync'));
    await beat(3);
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('1 note enregistrée.');
    expect(pagesInMemory(q)).toBe('3');
    const waiting = q('[data-slot="pages-waiting"]')!;
    expect(waiting.textContent).toContain('3 pages attendent sur la tablette');
    expect(waiting.textContent).toContain("seule la plus ancienne peut être lue tant qu'elle n'est pas effacée");
    expect(waiting.textContent).toContain('« Effacer de la tablette après import »');

    // The next sync finds nothing new, and the message stays.
    await click(action('sync'));
    await beat(3);
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('Aucune nouvelle page.');
    expect(q('[data-slot="pages-waiting"]')).not.toBeNull();

    // Turning deletion on hides it: the next sync gets the pages.
    await api.tabletSetOptions({ autoSync: false, deleteAfterImport: true, orientation: 'landscape', boardPosition: 'buttonsBottom', button: 'newPage' });
    await settle();
    expect(q('[data-slot="pages-waiting"]')).toBeNull();
  });

  it('says nothing about waiting pages when at most one is left, or when pages are deleted', async () => {
    const { q, action, click } = await render();
    await click(action('sync'));
    await beat(4);
    expect(q('[data-slot="pages-waiting"]')).toBeNull();

    await api.tabletSetOptions({ autoSync: false, deleteAfterImport: false, orientation: 'landscape', boardPosition: 'buttonsBottom', button: 'newPage' });
    mockTabletPatch({
      lastSync: { at: Date.now(), saved: ['a'], deleted: 0, error: null },
      device: { ...tablet.status!.device!, storedPages: 1 },
    });
    await settle();
    expect(q('[data-slot="pages-waiting"]')).toBeNull();
    mockTabletPatch({ device: { ...tablet.status!.device!, storedPages: 2 } });
    await settle();
    expect(q('[data-slot="pages-waiting"]')!.textContent).toContain('2 pages attendent');
  });

  it('says the date, the notes and the pages deleted of the last sync apart', async () => {
    const { q } = await render();
    mockTabletPatch({ lastSync: { at: Date.now(), saved: ['a', 'b', 'c'], deleted: 3, error: null } });
    await settle();
    // Each part is a line, as in a sync that failed.
    const parts = [...q('[data-slot="last-sync"]')!.children].map((el) => el.textContent);
    expect(parts).toEqual([expect.stringContaining('Dernière synchronisation'), '3 notes enregistrées.', '3 pages effacées de la tablette.']);
  });

  it('says why pages are left after a sync that the option, turned off meanwhile, ended', async () => {
    const { q } = await render();
    await api.tabletSetOptions({ autoSync: false, deleteAfterImport: false, orientation: 'landscape', boardPosition: 'buttonsBottom', button: 'newPage' });
    mockTabletPatch({
      lastSync: { at: Date.now(), saved: ['a'], deleted: 1, error: null },
      device: { ...tablet.status!.device!, storedPages: 2 },
    });
    await settle();
    expect(q('[data-slot="last-sync"]')!.textContent).toContain('1 page effacée de la tablette.');
    expect(q('[data-slot="pages-waiting"]')!.textContent).toContain('2 pages attendent sur la tablette');
  });

  it('says it in English too', async () => {
    const { q, action, click } = await render({ locale: 'en' });
    await api.tabletSetOptions({ autoSync: false, deleteAfterImport: false, orientation: 'landscape', boardPosition: 'buttonsBottom', button: 'newPage' });
    await settle();
    await click(action('sync'));
    await beat(3);
    const text = q('[data-slot="pages-waiting"]')!.textContent!;
    expect(text).toContain('3 pages are waiting on the tablet');
    expect(text).toContain('only the oldest one can be read until it is deleted');
    expect(text).toContain('"Delete from the tablet after import"');
  });

  it('waits for the tablet when it is not connected yet', async () => {
    mockTablet.inRange = false;
    const { q, action, click } = await render({ connect: false });
    expect(action('sync')!.disabled).toBe(false);
    await click(action('sync'));
    expect(q('[data-slot="hint"]')!.textContent).toContain('La synchronisation démarrera dès que la tablette sera connectée');
  });

  it('cannot sync during live mode or without a connection to wait for', async () => {
    const { action } = await render();
    mockTabletPatch({ connection: 'live' });
    await settle();
    expect(action('sync')!.disabled).toBe(true);
    mockTabletPatch({ connection: 'unavailable' });
    await settle();
    expect(action('sync')!.disabled).toBe(true);
  });

  it('shows why a sync was refused', async () => {
    const { q, action, click } = await render();
    vi.spyOn(api, 'tabletSync').mockRejectedValue({ code: 'tabletBusy', message: '' });
    await click(action('sync'));
    expect(q('[data-slot="tablet-error"]')!.textContent).toContain('La tablette est occupée');
    const dismiss = q('[data-slot="tablet-error"] button')!;
    await click(dismiss);
    expect(q('[data-slot="tablet-error"]')).toBeNull();
  });

  it('starts live mode', async () => {
    const { action, click, onlive } = await render();
    await click(action('live'));
    expect(onlive).toHaveBeenCalledOnce();
  });
});

describe('tablet panel: options', () => {
  const option = (target: HTMLElement, name: string, value?: string) =>
    target.querySelector<HTMLInputElement>(`input[data-option="${name}"]${value ? `[value="${value}"]` : ''}`)!;

  it('has deleting after import on by default, and says when the page is deleted', async () => {
    const { target } = await render({ manual: false });
    expect(option(target, 'deleteAfterImport').checked).toBe(true);
    expect(option(target, 'autoSync').checked).toBe(true);
    expect(target.textContent).toContain('Effacer de la tablette après import');
    expect(target.textContent).toContain("qu'après l'écriture et la vérification de son fichier");
    expect(option(target, 'deleteAfterImport').getAttribute('role')).toBe('switch');
    const hint = target.querySelector(`#${option(target, 'deleteAfterImport').getAttribute('aria-describedby')}`);
    expect(hint?.textContent).toContain('si quelque chose échoue, elle reste sur la tablette');
    // The protocol only hands over the oldest page: the option is how the others become readable.
    expect(hint?.textContent).toContain('ne livre que sa page la plus ancienne');
  });

  it('saves each option as soon as it changes', async () => {
    const save = vi.spyOn(api, 'tabletSetOptions');
    const { target, click } = await render();
    await click(option(target, 'deleteAfterImport'));
    await click(option(target, 'autoSync'));
    await click(option(target, 'button', 'newLayer'));
    await click(option(target, 'orientation', 'landscapeFlipped'));
    expect(save).toHaveBeenLastCalledWith({ autoSync: true, deleteAfterImport: false, orientation: 'landscapeFlipped', boardPosition: 'buttonsBottom', button: 'newLayer' });
    expect((await api.tabletStatus()).options).toEqual({
      autoSync: true,
      deleteAfterImport: false,
      orientation: 'landscapeFlipped',
      boardPosition: 'buttonsBottom',
      button: 'newLayer',
    });
    expect(option(target, 'orientation', 'landscapeFlipped').checked).toBe(true);
    expect(option(target, 'button', 'newLayer').checked).toBe(true);
    expect(option(target, 'deleteAfterImport').checked).toBe(false);
  });

  it('puts a switch back when the change is refused', async () => {
    const { target, q, click } = await render();
    vi.spyOn(api, 'tabletSetOptions').mockRejectedValue({ code: 'tablet', message: 'disk full' });
    await click(option(target, 'deleteAfterImport'));
    expect(option(target, 'deleteAfterImport').checked).toBe(true);
    expect(q('[data-slot="tablet-error"]')!.textContent).toContain('disk full');
  });

  it('speaks English', async () => {
    const { target } = await render({ locale: 'en' });
    expect(target.textContent).toContain('Delete from the tablet after import');
    expect(target.textContent).toContain('only once its file has been written to the library and checked');
    expect(target.textContent).toContain('hands over only its oldest page');
    expect(target.textContent).toContain('Tablet button in live mode');
    expect(target.textContent).toContain('Landscape upside down, button at the top');
  });
});

describe('tablet panel: tablet settings', () => {
  const nameField = (target: HTMLElement) => target.querySelector<HTMLInputElement>('#tablet-name')!;

  it('renames the tablet', async () => {
    const { q, action, click, type, target } = await render();
    expect(nameField(target).value).toBe('Bamboo Slate');
    expect(action('rename')!.disabled).toBe(true);
    await type(nameField(target), '  Classe 3B ');
    expect(action('rename')!.disabled).toBe(false);
    await click(action('rename'));
    expect(q('[data-slot="name"]')!.textContent).toBe('Classe 3B');
    expect(nameField(target).value).toBe('Classe 3B');
    expect(target.textContent).toContain('Tablette renommée.');
    expect((await api.tabletInfo())?.name).toBe('Classe 3B');
  });

  it('refuses a name of the wrong length or with accents, without asking the tablet', async () => {
    const rename = vi.spyOn(api, 'tabletRename');
    const { q, action, click, type, target } = await render();
    for (const bad of ['', '   ', 'Un nom beaucoup trop long', 'Éléphant']) {
      await type(nameField(target), bad);
      await click(action('rename'));
      expect(q('[role="alert"].error')?.textContent, bad).toContain('Le nom doit faire de 1 à 15 caractères');
      expect(nameField(target).getAttribute('aria-invalid')).toBe('true');
    }
    expect(rename).not.toHaveBeenCalled();
    // Typing again lifts the message.
    await type(nameField(target), 'Salle 12');
    expect(q('[role="alert"].error')).toBeNull();
    await click(action('rename'));
    expect(rename).toHaveBeenCalledWith('Salle 12');
  });

  it('says so when the tablet cannot be reached to rename it', async () => {
    mockTablet.inRange = false;
    const { q, action, click, type, target } = await render({ connect: false });
    await type(nameField(target), 'Salle 12');
    await click(action('rename'));
    expect(q('[data-slot="tablet-error"]')!.textContent).toContain("La tablette n'est pas connectée");
    expect(q('[data-slot="name"]')!.textContent).toBe('Bamboo Slate');
  });

  it('sets the clock and shows the drift left', async () => {
    const { q, action, click } = await render();
    expect(q('[data-slot="time-result"]')).toBeNull();
    mockTablet.drift = 0.4;
    await click(action('set-time'));
    expect(q('[data-slot="time-result"]')!.textContent).toContain('Heure réglée (écart restant : 0,4 s).');
  });

  it('shows the drift in English with a decimal point', async () => {
    const { q, action, click } = await render({ locale: 'en' });
    mockTablet.drift = 1.25;
    await click(action('set-time'));
    expect(q('[data-slot="time-result"]')!.textContent).toContain('Clock set (remaining drift: 1.3 s).');
  });

  it('forgets the tablet only after a confirmation', async () => {
    const { q, action, click, target } = await render();
    await click(action('forget'));
    const dialog = q('[role="alertdialog"]')!;
    expect(dialog.textContent).toContain('Oublier la tablette « Bamboo Slate » ?');
    expect(await api.tabletInfo()).not.toBeNull();

    await click([...dialog.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Annuler')!);
    expect(q('[role="alertdialog"]')).toBeNull();
    expect(await api.tabletInfo()).not.toBeNull();

    await click(action('forget'));
    await click(action('forget-yes'));
    expect(await api.tabletInfo()).toBeNull();
    // The panel now offers to register one.
    expect(action('register')).not.toBeNull();
    expect(target.textContent).toContain("Aucune tablette n'est enregistrée.");
    expect(action('sync')).toBeNull();
  });
});

describe('tablet panel: no tablet registered', () => {
  it('offers to register the Slate or to add the Xiaomi tablet, and nothing else of the tablet', async () => {
    const { q, action, target } = await render({ forget: true });
    expect(action('register')).not.toBeNull();
    expect(action('add-blackboard')).not.toBeNull();
    expect(target.textContent).toContain('Enregistrez votre Bamboo Slate');
    expect(target.textContent).toContain('ajoutez votre tablette Xiaomi');
    for (const name of ['sync', 'live', 'rename', 'set-time', 'forget']) expect(action(name), name).toBeNull();
    expect(q('[data-slot="tablet-options"]')).toBeNull();
    // The test of the tablet stays reachable.
    expect(action('test')).not.toBeNull();
  });

  it('offers no addition while Bluetooth is off, and says why under the buttons', async () => {
    const { q, action, target } = await render({ forget: true });
    expect(q('[data-slot="add-unavailable"]')).toBeNull();
    // The service would refuse with the error its status holds already, and say nothing more.
    mockTabletPatch({ connection: 'unavailable', error: { code: 'bluetoothOff', message: '' } });
    await settle();
    expect(action('register')!.disabled).toBe(true);
    expect(action('add-blackboard')!.disabled).toBe(true);
    expect(q('[data-slot="add-unavailable"]')!.textContent).toBe(
      "Impossible d'ajouter une tablette pour le moment. Le Bluetooth est désactivé : activez-le dans les paramètres de Windows.",
    );
    // The « Tablets » tab says so too.
    const known = target.querySelector('[data-tab-panel="tablets"]')!;
    expect(known.querySelector<HTMLButtonElement>('[data-action="register"]')!.disabled).toBe(true);
    expect(known.querySelector('[data-slot="add-unavailable"]')).not.toBeNull();
    // Bluetooth back: both again.
    mockTabletPatch({ connection: 'notRegistered', error: null });
    await settle();
    expect(action('register')!.disabled).toBe(false);
    expect(q('[data-slot="add-unavailable"]')).toBeNull();
  });

  it('opens the wizard on its warning', async () => {
    const { q, action, click } = await render({ forget: true });
    expect(q('.register-wizard')).toBeNull();
    await click(action('register'));
    expect(q('.register-wizard [data-step]')?.getAttribute('data-step')).toBe('warning');
  });

  it('shows the new tablet once the wizard is through', async () => {
    const { q, action, click } = await render({ forget: true });
    await click(action('register'));
    await click(q('[data-action="continue"]'));
    await beat(4);
    expect(q('.register-wizard [data-step]')?.getAttribute('data-step')).toBe('done');
    await beat(1);
    await click(q('[data-action="finish"]'));
    expect(q('.register-wizard')).toBeNull();
    expect(action('register')).toBeNull();
    expect(action('sync')).not.toBeNull();
    expect(q('[data-slot="name"]')!.textContent).toBe('Bamboo Slate');
  });

  it('says so in English', async () => {
    const { target } = await render({ forget: true, locale: 'en' });
    expect(target.textContent).toContain('No tablet is registered.');
    expect(target.textContent).toContain('Register the Bamboo Slate');
    expect(target.textContent).toContain('Add the Xiaomi tablet');
  });

  it('shows a message while the state is not known yet', async () => {
    vi.spyOn(api, 'tabletSubscribe').mockImplementation(() => new Promise(() => {}));
    const { q } = await render({ connect: false });
    expect(q('[data-slot="loading"]')!.textContent).toContain("Lecture de l'état de la tablette");
  });
});
