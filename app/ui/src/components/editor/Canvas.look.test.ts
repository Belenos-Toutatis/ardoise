// @vitest-environment jsdom
/// <reference types="node" />
// How the editor's canvas draws the tools, as the exports and the live view do (audit R3-2): the felt tip and the chalk
// a little transparent, the highlighter screened (not multiplied) over a dark paper, the white ink black where what is
// under it is white (`lib/ink-ground.ts`), the page's image included.
import { mount, tick, unmount } from 'svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { api } from '../../lib/api';
import { setBackgroundImage } from '../../lib/editor/image';
import { DEFAULT_TOOLS, docFromNote, type Doc } from '../../lib/editor/state';
import { hline, note } from '../../lib/editor/test-fixtures';
import { instantiateInk, type Ink, type Tool } from '../../lib/ink';
import type { Rgb } from '../../lib/ink-ground';
import type { BackgroundImage, Paper, Rgba } from '../../lib/note';
import Canvas from './Canvas.svelte';
import CanvasHarness from './CanvasHarness.svelte';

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
});

const WHITE = { r: 255, g: 255, b: 255, a: 255 };
/** An A4 portrait worksheet on the landscape page, as the import places it: whole, in the middle. */
const IMAGE: BackgroundImage = { name: 'fiche.png', rect: { x: 7213, y: 0, width: 15274, height: 21600 }, quarterTurns: 0, opacity: 1 };

/** A stroke in the margin of the worksheet, and the same one on it (`paths`). */
async function render(tool: Tool, paper: Paper = 'white', extra: { color?: Rgba; image?: boolean } = {}) {
  const lines = [hline(1000, 5000, 3000), hline(9000, 13000, 3000)].map((line) => ({ ...line, tool, ...(extra.color ? { color: extra.color } : {}) }));
  const base = note(lines);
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
  const paths = [...svg.querySelectorAll<SVGPathElement>('path[data-stroke]')];
  expect(paths).toHaveLength(2);
  return { path: paths[0], fills: () => paths.map((path) => path.getAttribute('fill')), screened: () => paths.map((path) => path.classList.contains('screened')) };
}

/** The background comes from Rust with this tone: what its image makes of the ink. */
function toned(tone: Rgb | null) {
  return vi.spyOn(api, 'renderBackground').mockResolvedValue({ url: 'data:image/png;base64,QUJD', tone });
}

describe('the canvas draws the tools like the exports', () => {
  it('makes the felt tip and the chalk a little transparent, the other tools opaque', async () => {
    expect((await render('feltTip')).path.getAttribute('fill-opacity')).toBe('0.9');
    cleanup?.();
    expect((await render('chalk')).path.getAttribute('fill-opacity')).toBe('0.95');
    cleanup?.();
    expect((await render('ballpoint')).path.getAttribute('fill-opacity')).toBe('1');
  });

  it('screens the highlighter on slate or on a dark custom paper, not on white or kraft', async () => {
    const screened = async (paper: Paper) => {
      const drawn = await render('highlighter', paper);
      expect(drawn.path.classList.contains('highlighter')).toBe(true);
      cleanup?.();
      return drawn.screened();
    };
    expect(await screened('slate')).toEqual([true, true]);
    expect(await screened({ custom: { r: 10, g: 10, b: 60, a: 255 } })).toEqual([true, true]);
    expect(await screened('white')).toEqual([false, false]);
    expect(await screened('kraft')).toEqual([false, false]);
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

  it('goes by the image where it is and by the paper beside it: a worksheet over slate, a dark photo on a white page', async () => {
    const [white, black] = ['rgba(255, 255, 255, 1.000)', 'rgba(0, 0, 0, 1.000)'];
    const look = async (tone: Rgb | null, ...args: Parameters<typeof render>) => {
      toned(tone);
      const drawn = await render(...args);
      // The image's colour counts once its picture is there.
      await new Promise((resolve) => setTimeout(resolve, 20));
      await tick();
      cleanup?.();
      return drawn;
    };
    for (const grey of [250, 180]) {
      expect((await look([grey, grey, grey], 'chalk', 'slate', { color: WHITE, image: true })).fills()).toEqual([white, black]);
      expect((await look([grey, grey, grey], 'highlighter', 'slate', { image: true })).screened()).toEqual([true, false]);
      // A white ballpoint hides something there.
      expect((await look([grey, grey, grey], 'ballpoint', 'slate', { color: WHITE, image: true })).fills()).toEqual([white, white]);
    }
    expect((await look([70, 60, 90], 'chalk', 'white', { color: WHITE, image: true })).fills()).toEqual([black, white]);
    expect((await look([70, 60, 90], 'highlighter', 'white', { image: true })).screened()).toEqual([false, true]);
    // An image too faint to count, or without its pixels: the paper everywhere, kraft here.
    expect((await look(null, 'chalk', 'kraft', { color: WHITE, image: true })).fills()).toEqual([white, white]);
    expect((await look([190, 190, 190], 'chalk', 'kraft', { color: WHITE, image: true })).fills()).toEqual([white, black]);
  });

  it('goes by the image as it is now when it is moved, made paler or on a page of another size', async () => {
    const chalk = { ...hline(9000, 13000, 3000), tool: 'chalk' as const, color: WHITE };
    let doc = setBackgroundImage(docFromNote(note([chalk])), IMAGE, { key: 'k1', width: 40, height: 20 });
    const target = document.createElement('div');
    document.body.append(target);
    const component = mount(CanvasHarness, { target, props: { initial: doc, tools: { ...DEFAULT_TOOLS }, ink, onchange: vi.fn() } });
    cleanup = () => {
      unmount(component);
      target.remove();
    };
    const turnsTo = async (change: (from: Doc) => Doc, tone: Rgb | null, fill: string) => {
      toned(tone);
      doc = change(doc);
      component.show(doc);
      await vi.waitFor(() => expect(target.querySelector('path[data-stroke]')?.getAttribute('fill')).toBe(fill));
    };
    const [white, black] = ['rgba(255, 255, 255, 1.000)', 'rgba(0, 0, 0, 1.000)'];
    const image = (from: Doc) => from.note.backgroundImage!;
    const withNote = (from: Doc, extra: Partial<Doc['note']>): Doc => ({ ...from, note: { ...from.note, ...extra } });
    await turnsTo((from) => from, [60, 50, 70], white);
    await turnsTo((from) => withNote(from, { backgroundImage: { ...image(from), rect: { ...IMAGE.rect, x: 7000 } } }), [250, 250, 250], black);
    await turnsTo((from) => withNote(from, { backgroundImage: { ...image(from), opacity: 0.6 } }), [60, 50, 70], white);
    // Too faint to count: the white paper.
    await turnsTo((from) => withNote(from, { backgroundImage: { ...image(from), opacity: 0.4 } }), null, black);
    await turnsTo((from) => withNote(from, { backgroundImage: { ...image(from), opacity: 1 } }), [60, 50, 70], white);
    // The page alone: the image is at the same place, but another part of it is on the page.
    await turnsTo((from) => withNote(from, { page: { width: 29700, height: 29700 } }), [250, 250, 250], black);
  });
});
