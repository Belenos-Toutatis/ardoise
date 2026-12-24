// @vitest-environment jsdom
// The split panel's own texts: what is counted, and when.
import { mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { EMPTY_PREVIEW, type SplitPreview } from '../../lib/editor/split';
import type { SoundSplit } from '../../lib/editor/split-sound';
import { setLocale } from '../../lib/i18n.svelte';
import SplitPanel from './SplitPanel.svelte';

let cleanup: (() => void) | null = null;
afterEach(() => {
  cleanup?.();
  cleanup = null;
  setLocale('fr');
});

function render(mode: 'time' | 'zone', hasZone: boolean, preview: SplitPreview) {
  const target = document.createElement('div');
  const component = mount(SplitPanel, {
    target,
    props: {
      mode,
      range: { min: 0, max: 1000 },
      at: 500,
      hasZone,
      preview,
      title: 'Suite',
      narrated: false,
      dirty: false,
      busy: false,
      error: null,
      onmode: vi.fn(),
      onat: vi.fn(),
      onedittitle: vi.fn(),
      onclearzone: vi.fn(),
      onconfirm: vi.fn(),
      oncancel: vi.fn(),
    },
  });
  cleanup = () => unmount(component);
  return target.querySelector('.split-counts')?.textContent ?? null;
}

describe('the counts of the split panel', () => {
  it('count what stays and what leaves, strokes, texts and equations alike', () => {
    const preview = { ...EMPTY_PREVIEW, keptCount: 2, movedCount: 5 };
    setLocale('fr');
    expect(render('time', false, preview)).toBe('Éléments qui restent ici : 2 · éléments qui partent : 5');
    cleanup?.();
    setLocale('en');
    expect(render('zone', true, preview)).toBe('Items staying here: 2 · items leaving: 5');
  });

  it('are not shown before a zone is traced', () => {
    setLocale('fr');
    expect(render('zone', false, EMPTY_PREVIEW)).toBeNull();
  });
});

describe('the sound in the split panel', () => {
  interface Given {
    mode?: 'time' | 'zone';
    soundWaits?: boolean;
    cutSound?: boolean;
    overlapMs?: number;
    sounds?: SoundSplit | null;
    busy?: boolean;
  }

  function panel(given: Given = {}) {
    const target = document.createElement('div');
    document.body.append(target);
    const oncutsound = vi.fn();
    const onoverlap = vi.fn();
    const component = mount(SplitPanel, {
      target,
      props: {
        mode: 'time',
        range: { min: 0, max: 60_000 },
        at: 30_000,
        hasZone: false,
        preview: { ...EMPTY_PREVIEW, keptCount: 1, movedCount: 1 },
        title: 'Suite',
        narrated: true,
        dirty: false,
        busy: false,
        error: null,
        onmode: vi.fn(),
        onat: vi.fn(),
        onedittitle: vi.fn(),
        onclearzone: vi.fn(),
        onconfirm: vi.fn(),
        oncancel: vi.fn(),
        oncutsound,
        onoverlap,
        ...given,
      },
    });
    cleanup = () => {
      unmount(component);
      target.remove();
    };
    const plain = (text: string | null | undefined) => text?.replace(/[\u00a0\u202f]/g, ' ').trim() ?? null;
    return {
      oncutsound,
      onoverlap,
      group: target.querySelector('.split-sound'),
      radio: (value: string) => target.querySelector<HTMLInputElement>(`.split-sound input[value="${value}"]`)!,
      slider: target.querySelector<HTMLInputElement>('[data-field="sound-overlap"]'),
      value: plain(target.querySelector('[data-slot="sound-overlap"]')?.textContent),
      said: plain(target.querySelector('[data-slot="split-narration"]')?.textContent),
      waits: plain(target.querySelector('[data-slot="split-sound-waits"]')?.textContent),
    };
  }

  it('stays whole at first; cutting it is a second choice, with its slider only then', () => {
    setLocale('fr');
    const whole = panel();
    expect(whole.group?.getAttribute('role')).toBe('radiogroup');
    expect(whole.radio('whole').checked).toBe(true);
    expect(whole.slider).toBeNull();
    expect(whole.said).toBe("La narration reste ici en entier : la nouvelle note n'en aura pas.");
    whole.radio('cut').click();
    expect(whole.oncutsound).toHaveBeenCalledWith(true);
    cleanup?.();

    const cut = panel({ cutSound: true, sounds: { kept: 32_000, moved: 92_000, shared: 4000 } });
    expect(cut.radio('cut').checked).toBe(true);
    expect(cut.slider).toMatchObject({ min: '0', max: '10000', step: '500', value: '2000' });
    expect(cut.slider!.closest('label')!.textContent).toContain('Paroles gardées de chaque côté de la coupure');
    expect(cut.slider!.getAttribute('aria-valuetext')).toBe('2 secondes');
    expect(cut.said).toBe('Cette note gardera 0:32 de son et la nouvelle en aura 1:32, dont 4 secondes en commun autour de la coupure.');
    cut.slider!.value = '3500';
    cut.slider!.dispatchEvent(new Event('input', { bubbles: true }));
    expect(cut.onoverlap).toHaveBeenCalledWith(3500);
    cut.radio('whole').click();
    expect(cut.oncutsound).toHaveBeenCalledWith(false);
  });

  it('says the slider in words, in both languages', () => {
    const said = (overlapMs: number) => {
      const { value } = panel({ cutSound: true, overlapMs });
      cleanup?.();
      return value;
    };
    setLocale('fr');
    expect([0, 500, 1000, 1500, 2500, 10_000].map(said)).toEqual([
      'Aucune : le son est coupé net',
      '0,5 seconde',
      '1 seconde',
      '1,5 seconde',
      '2,5 secondes',
      '10 secondes',
    ]);
    setLocale('en');
    expect([0, 500, 1000, 2500].map(said)).toEqual(['None: the sound is cut clean', '0.5 seconds', '1 second', '2.5 seconds']);
  });

  it('says when one note will have no sound, and nothing is shared without an overlap', () => {
    setLocale('fr');
    const said = (sounds: SoundSplit | null) => {
      const panelSays = panel({ cutSound: true, sounds }).said;
      cleanup?.();
      return panelSays;
    };
    expect(said({ kept: 5000, moved: 0, shared: 0 })).toBe(
      "Le son finit avant la coupure : il reste ici en entier, la nouvelle note n'en aura pas.",
    );
    expect(said({ kept: 0, moved: 5000, shared: 0 })).toBe(
      "Le son commence après la coupure : il part en entier dans la nouvelle note, il n'en reste pas ici.",
    );
    expect(said({ kept: 5000, moved: 6000, shared: 0 })).toBe('Cette note gardera 0:05 de son et la nouvelle en aura 0:06.');
    // Less than a second is still a sound.
    expect(said({ kept: 300, moved: 6000, shared: 0 })).toBe('Cette note gardera 0,3 seconde de son et la nouvelle en aura 0:06.');
    expect(said({ kept: 6000, moved: 20, shared: 0 })).toBe('Cette note gardera 0:06 de son et la nouvelle en aura 0,1 seconde.');
    expect(said(null)).toBeNull();
  });

  it('always stays whole with a zone, without a choice', () => {
    setLocale('fr');
    const zone = panel({ mode: 'zone', cutSound: true, sounds: null });
    expect(zone.group).toBeNull();
    expect(zone.slider).toBeNull();
    expect(zone.said).toBe("La narration reste ici en entier : la nouvelle note n'en aura pas.");
  });

  it('cannot be cut while it waits to be saved with the note, nor changed during the split', () => {
    setLocale('fr');
    const waiting = panel({ soundWaits: true, cutSound: true });
    expect(waiting.radio('cut').disabled).toBe(true);
    expect(waiting.radio('whole').checked).toBe(true);
    expect(waiting.slider).toBeNull();
    expect(waiting.waits).toBe("Enregistrez d'abord la note : son nouveau son n'y est pas encore.");
    cleanup?.();
    const busy = panel({ cutSound: true, busy: true, sounds: { kept: 1000, moved: 1000, shared: 0 } });
    expect([busy.radio('whole').disabled, busy.radio('cut').disabled, busy.slider!.disabled]).toEqual([true, true, true]);
  });
});
