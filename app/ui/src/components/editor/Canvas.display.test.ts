// @vitest-environment jsdom
/// <reference types="node" />
// What the editor's canvas takes from the screen it is on: the density the paper is drawn at, and the room the equation
// panel has.
import { createRawSnippet, mount, tick, unmount } from 'svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { api } from '../../lib/api';
import { DEFAULT_TOOLS, docFromNote } from '../../lib/editor/state';
import { hline, note } from '../../lib/editor/test-fixtures';
import { instantiateInk, type Ink } from '../../lib/ink';
import Canvas from './Canvas.svelte';

let ink: Ink;
beforeAll(async () => {
  const { readFileSync } = await import('node:fs');
  const { resolve } = await import('node:path');
  ink = await instantiateInk(readFileSync(resolve(process.cwd(), 'ui/src/assets/ardoise_ink.wasm')));
});

let cleanup: (() => void) | null = null;
afterEach(() => {
  cleanup?.();
  cleanup = null;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('the density of the screen', () => {
  it('draws the paper again when the window goes to a denser screen, and back', async () => {
    // One media query per density, as the browser has: it tells once it no longer holds.
    const queries: { media: string; changed: Set<() => void> }[] = [];
    vi.stubGlobal('matchMedia', (media: string) => {
      const query = { media, changed: new Set<() => void>() };
      queries.push(query);
      return {
        media,
        addEventListener: (_: string, listener: () => void) => query.changed.add(listener),
        removeEventListener: (_: string, listener: () => void) => query.changed.delete(listener),
      };
    });
    const goTo = async (from: number, to: number) => {
      vi.stubGlobal('devicePixelRatio', to);
      for (const query of queries.filter((q) => q.media === `(resolution: ${from}dppx)`)) for (const listener of [...query.changed]) listener();
      await tick();
    };
    const paper = vi.spyOn(api, 'renderBackground');
    vi.stubGlobal('devicePixelRatio', 1);
    const target = document.createElement('div');
    document.body.append(target);
    const component = mount(Canvas, {
      target,
      props: { doc: docFromNote(note([hline(1000, 5000, 3000)])), tools: { ...DEFAULT_TOOLS }, ink, readonly: false, onchange: vi.fn(), onselect: vi.fn() },
    });
    const listeners = () => queries.reduce((n, q) => n + q.changed.size, 0);
    cleanup = () => {
      unmount(component);
      target.remove();
    };
    await tick();
    const widths = () => paper.mock.calls.map(([, , width]) => width);
    const first = widths().at(-1)!;
    await goTo(1, 2);
    expect(widths().at(-1)).toBe(first * 2);
    await goTo(2, 1);
    expect(widths().at(-1)).toBe(first);
    expect(listeners()).toBe(1);
    cleanup();
    cleanup = null;
    expect(listeners()).toBe(0);
  });
});

describe('the place of the equation panel', () => {
  /** The place given to the panel, the canvas area being `width` by `height` pixels, for an equation at `at` (page units). */
  async function placeIn(width: number, height: number, at: { x: number; y: number }) {
    vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(width);
    vi.spyOn(Element.prototype, 'clientHeight', 'get').mockReturnValue(height);
    type Place = { left: number; top: number; width: number; maxHeight: number };
    let place: (() => Place) | null = null;
    const target = document.createElement('div');
    document.body.append(target);
    const component = mount(Canvas, {
      target,
      props: {
        doc: docFromNote(note([])),
        tools: { ...DEFAULT_TOOLS, mode: 'equation' },
        ink,
        readonly: false,
        onchange: vi.fn(),
        onselect: vi.fn(),
        equationAnchor: at,
        equationPanel: createRawSnippet<[Place]>((given) => ({
          render: () => '<p>panel</p>',
          setup: () => void (place = given),
        })),
      },
    });
    cleanup = () => {
      unmount(component);
      target.remove();
    };
    await tick();
    return place!();
  }

  it('never passes the bottom of the canvas area, in a low window or for a tall equation', async () => {
    for (const [width, height] of [
      [500, 236],
      [800, 443],
      [1600, 1000],
    ]) {
      for (const y of [500, 6000, 12000, 21000]) {
        const place = await placeIn(width, height, { x: 9000, y });
        expect(place.top, `${height} px, ${y}`).toBeGreaterThanOrEqual(8);
        expect(place.top + place.maxHeight, `${height} px, ${y}`).toBeLessThanOrEqual(height - 8);
        expect(place.maxHeight, `${height} px, ${y}`).toBeGreaterThanOrEqual(Math.min(400, height - 16));
        cleanup?.();
        cleanup = null;
        vi.restoreAllMocks();
      }
    }
  });
});
