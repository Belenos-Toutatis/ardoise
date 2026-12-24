// @vitest-environment jsdom
// What the export and print dialogs say of the white ink: the image of a note in memory (the editor's) is rendered only
// when the answer depends on it, the notes of the library are asked one at a time and once each. The rule itself:
// `export-options.test.ts`, `ink-ground.test.ts`.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { api } from './api';
import { hline, note as noteOf } from './editor/test-fixtures';
import type { Rgb } from './ink-ground';
import { WhiteInk, factsOf } from './light-ink';
import type { BackgroundImage, ExportSource, Note } from './note';

const WHITE = { r: 255, g: 255, b: 255, a: 255 };
/** An A4 portrait worksheet on the landscape page, as the import places it: whole, in the middle. */
const IMAGE: BackgroundImage = { name: 'fiche.png', rect: { x: 7213, y: 0, width: 15274, height: 21600 }, quarterTurns: 0, opacity: 1 };

/** A white page with that image, and a line of chalk from `x`. */
function page(x: number): Note {
  return { ...noteOf([{ ...hline(x, x + 4000, 3000), tool: 'chalk', color: WHITE }]), backgroundImage: IMAGE };
}

const count = (sources: ExportSource[], white = new WhiteInk()) => white.count(sources, new AbortController().signal);
const paths = (...names: string[]): ExportSource[] => names.map((path) => ({ path }));

afterEach(() => vi.restoreAllMocks());

describe('the white ink of a note in memory', () => {
  it('is black without a dark photo it is on, not without a worksheet, where it is black already', async () => {
    const picture = (tone: Rgb | null) => ({ url: 'data:image/png;base64,QUJD', tone });
    const render = vi.spyOn(api, 'renderBackground').mockResolvedValue(picture([60, 50, 70]));
    const source = { path: 'note.ardoise', note: page(12000), imageKey: 'k1' };
    expect(await count([source])).toBe(1);
    render.mockResolvedValue(picture([180, 180, 180]));
    expect(await count([source])).toBe(0);
    // A photo too faint to count: on the white paper, chalk is black already.
    render.mockResolvedValue(picture(null));
    expect(await count([source])).toBe(0);
    expect(render).toHaveBeenCalledTimes(3);
    expect(render.mock.calls[0].slice(0, 2)).toEqual([source.note.page, source.note.background]);
    expect(render.mock.calls[0][3]).toEqual({ image: IMAGE, key: 'k1' });
  });

  it('does not render an image that changes nothing, and does without one that cannot be drawn', async () => {
    const render = vi.spyOn(api, 'renderBackground').mockRejectedValue(new Error('gone'));
    const one = (x: number, imageKey?: string) => count([{ path: 'note.ardoise', note: page(x), imageKey }]);
    expect(await one(1000, 'k1')).toBe(0);
    expect(await one(12000)).toBe(0);
    expect(render).not.toHaveBeenCalled();
    expect(await one(12000, 'k1')).toBe(0);
    expect(render).toHaveBeenCalledTimes(1);
  });

  it('is not looked at for the facts asked when a dialog opens', async () => {
    const [render, white] = [vi.spyOn(api, 'renderBackground'), vi.spyOn(api, 'whiteTurnsBlack')];
    vi.spyOn(api, 'exportFacts').mockResolvedValue([null]);
    const facts = await factsOf([{ path: 'note.ardoise', note: page(12000), imageKey: 'k1' }, { path: 'autre.ardoise' }]);
    expect(facts).toEqual([{ page: page(0).page, visibleLayers: 1, hiddenContent: false }]);
    expect(render).not.toHaveBeenCalled();
    expect(white).not.toHaveBeenCalled();
  });
});

describe('the white ink of notes of the library', () => {
  it('is asked of one note at a time, once for each', async () => {
    let asking = 0;
    const ask = vi.spyOn(api, 'whiteTurnsBlack').mockImplementation(async (path) => {
      asking += 1;
      expect(asking).toBe(1);
      await new Promise((resolve) => setTimeout(resolve, 1));
      asking -= 1;
      return path !== 'b';
    });
    const white = new WhiteInk();
    expect(await count(paths('a', 'b', 'c'), white)).toBe(2);
    expect(await count(paths('a', 'b', 'c'), white)).toBe(2);
    // Another selection: only the note it adds.
    expect(await count(paths('c', 'd'), white)).toBe(2);
    expect(ask.mock.calls.map(([path]) => path)).toEqual(['a', 'b', 'c', 'd']);
  });

  it('is not asked further once it is of no use, and goes on from there', async () => {
    const release: ((black: boolean) => void)[] = [];
    const ask = vi.spyOn(api, 'whiteTurnsBlack').mockImplementation(() => new Promise((resolve) => release.push(resolve)));
    const white = new WhiteInk();
    const stop = new AbortController();
    const first = white.count(paths('a', 'b'), stop.signal);
    stop.abort();
    release[0](true);
    expect(await first).toBeNull();
    expect(ask).toHaveBeenCalledTimes(1);
    const again = count(paths('a', 'b'), white);
    await vi.waitFor(() => expect(release).toHaveLength(2));
    release[1](false);
    expect(await again).toBe(1);
    expect(ask.mock.calls.map(([path]) => path)).toEqual(['a', 'b']);
  });

  it('says nothing of a note that cannot be asked', async () => {
    vi.spyOn(api, 'whiteTurnsBlack').mockImplementation(async (path) => {
      if (path === 'a') throw { code: 'noLibrary', message: '' };
      return true;
    });
    expect(await count(paths('a', 'b'))).toBe(1);
  });
});
