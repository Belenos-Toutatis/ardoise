// @vitest-environment jsdom
/// <reference types="node" />
// How the editor's canvas draws the tools, as the exports and the live view do (audit R3-2): the felt tip and the chalk
// a little transparent, the highlighter screened (not multiplied) over a dark paper, the white ink black where what is
// under it is white (`lib/ink-ground.ts`), the page's image included.
import { mount, tick, unmount } from 'svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { setBackgroundImage } from '../../lib/editor/image';
import { DEFAULT_TOOLS, docFromNote } from '../../lib/editor/state';
import { hline, note } from '../../lib/editor/test-fixtures';
import { instantiateInk, type Ink, type Tool } from '../../lib/ink';
import { FakeContext } from '../../lib/live-fake-canvas';
import type { BackgroundImage, Paper, Rgba } from '../../lib/note';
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
});

const WHITE = { r: 255, g: 255, b: 255, a: 255 };
const IMAGE: BackgroundImage = { name: 'fiche.png', rect: { x: 0, y: 0, width: 20000, height: 10000 }, quarterTurns: 0, opacity: 1 };

async function render(tool: Tool, paper: Paper = 'white', extra: { color?: Rgba; image?: boolean } = {}) {
  const line = { ...hline(1000, 5000, 3000), tool };
  const base = note([extra.color ? { ...line, color: extra.color } : line]);
  const plain = docFromNote({ ...base, background: { ...base.background, paper } });
  const doc = extra.image ? setBackgroundImage(plain, IMAGE, { key: 'k1', width: 40, height: 20 }) : plain;
  const target = document.createElement('div');
  document.body.append(target);
  const component = mount(Canvas, { target, props: { doc, tools: { ...DEFAULT_TOOLS }, ink, readonly: false, onchange: vi.fn(), onselect: vi.fn() } });
  cleanup = () => {
    unmount(component);
    target.remove();
  };
  await tick();
  const svg = target.querySelector<SVGSVGElement>('svg.canvas')!;
  return { svg, path: svg.querySelector<SVGPathElement>('path[data-stroke]')! };
}

describe('the canvas draws the tools like the exports', () => {
  it('makes the felt tip and the chalk a little transparent, the other tools opaque', async () => {
    expect((await render('feltTip')).path.getAttribute('fill-opacity')).toBe('0.9');
    cleanup?.();
    expect((await render('chalk')).path.getAttribute('fill-opacity')).toBe('0.95');
    cleanup?.();
    expect((await render('ballpoint')).path.getAttribute('fill-opacity')).toBe('1');
  });

  it('takes the ground of the page as dark for a slate or a dark custom paper, not for white or kraft', async () => {
    expect((await render('highlighter', 'slate')).svg.classList.contains('dark-ground')).toBe(true);
    cleanup?.();
    expect((await render('highlighter', { custom: { r: 10, g: 10, b: 60, a: 255 } })).svg.classList.contains('dark-ground')).toBe(true);
    cleanup?.();
    const white = await render('highlighter', 'white');
    expect(white.svg.classList.contains('dark-ground')).toBe(false);
    expect(white.path.classList.contains('highlighter')).toBe(true);
    cleanup?.();
    expect((await render('highlighter', 'kraft')).svg.classList.contains('dark-ground')).toBe(false);
  });

  it('draws white ink black where what is under it is white: chalk on white paper, not a white ballpoint', async () => {
    const fill = async (...args: Parameters<typeof render>) => {
      const { path } = await render(...args);
      cleanup?.();
      return path.getAttribute('fill');
    };
    expect(await fill('chalk', 'white', { color: WHITE })).toBe('rgba(0, 0, 0, 1.000)');
    expect(await fill('chalk', 'slate', { color: WHITE })).toBe('rgba(255, 255, 255, 1.000)');
    expect(await fill('ballpoint', 'white', { color: WHITE })).toBe('rgba(255, 255, 255, 1.000)');
    expect(await fill('ballpoint', 'kraft', { color: WHITE })).toBe('rgba(255, 255, 255, 1.000)');
  });

  it('goes by the image that covers the paper: a worksheet over slate is a light page, a dark photo is not', async () => {
    class LoadedImage {
      onload: (() => void) | null = null;
      set src(_: string) {
        queueMicrotask(() => this.onload?.());
      }
    }
    vi.stubGlobal('Image', LoadedImage);
    const spy = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => new FakeContext() as unknown as RenderingContext);
    try {
      FakeContext.pixel = [250, 250, 250];
      const sheet = await render('ballpoint', 'slate', { color: WHITE, image: true });
      await vi.waitFor(() => expect(sheet.path.getAttribute('fill')).toBe('rgba(0, 0, 0, 1.000)'));
      expect(sheet.svg.classList.contains('dark-ground')).toBe(false);
      cleanup?.();
      FakeContext.pixel = [70, 60, 90];
      const photo = await render('chalk', 'white', { color: WHITE, image: true });
      await vi.waitFor(() => expect(photo.svg.classList.contains('dark-ground')).toBe(true));
      expect(photo.path.getAttribute('fill')).toBe('rgba(255, 255, 255, 1.000)');
    } finally {
      FakeContext.pixel = null;
      spy.mockRestore();
      vi.unstubAllGlobals();
    }
  });
});
