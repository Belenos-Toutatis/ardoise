// @vitest-environment jsdom
// The split panel's own texts: what is counted, and when.
import { mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { EMPTY_PREVIEW, type SplitPreview } from '../../lib/editor/split';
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
