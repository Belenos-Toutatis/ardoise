// @vitest-environment jsdom
// What the export and print dialogs know of the white ink of a note in memory (the editor's): its image is rendered and
// looked at only when the answer depends on it. The rule itself: `export-options.test.ts`, `ink-ground.test.ts`.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api } from './api';
import { hline, note as noteOf } from './editor/test-fixtures';
import { factsOf, turnedBlack } from './light-ink';
import { FakeContext } from './live-fake-canvas';
import type { BackgroundImage, Note } from './note';

const WHITE = { r: 255, g: 255, b: 255, a: 255 };
/** An A4 portrait worksheet on the landscape page, as the import places it: whole, in the middle. */
const IMAGE: BackgroundImage = { name: 'fiche.png', rect: { x: 7213, y: 0, width: 15274, height: 21600 }, quarterTurns: 0, opacity: 1 };

/** A white page with that image, and a line of chalk from `x`. */
function page(x: number): Note {
  return { ...noteOf([{ ...hline(x, x + 4000, 3000), tool: 'chalk', color: WHITE }]), backgroundImage: IMAGE };
}

class LoadedImage {
  onload: (() => void) | null = null;
  set src(_: string) {
    queueMicrotask(() => this.onload?.());
  }
}

beforeEach(() => {
  vi.stubGlobal('Image', LoadedImage);
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => new FakeContext() as unknown as RenderingContext);
});

afterEach(() => {
  FakeContext.pixel = null;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('the white ink of a note in memory', () => {
  it('is black without a dark photo it is on, not without a worksheet, where it is black already', async () => {
    const render = vi.spyOn(api, 'renderBackground').mockResolvedValue('data:image/png;base64,QUJD');
    const source = { path: 'note.ardoise', note: page(12000), imageKey: 'k1' };
    FakeContext.pixel = [60, 50, 70];
    expect(turnedBlack(await factsOf([source]))).toBe(1);
    FakeContext.pixel = [180, 180, 180];
    expect(turnedBlack(await factsOf([source]))).toBe(0);
    expect(render).toHaveBeenCalledTimes(2);
    expect(render.mock.calls[0].slice(0, 2)).toEqual([source.note.page, source.note.background]);
    expect(render.mock.calls[0][3]).toEqual({ image: IMAGE, key: 'k1' });
  });

  it('does not render an image that changes nothing, and does without one that cannot be drawn', async () => {
    const render = vi.spyOn(api, 'renderBackground').mockRejectedValue(new Error('gone'));
    const facts = (x: number, imageKey?: string) => factsOf([{ path: 'note.ardoise', note: page(x), imageKey }]);
    expect(turnedBlack(await facts(1000, 'k1'))).toBe(0);
    expect(turnedBlack(await facts(12000))).toBe(0);
    expect(render).not.toHaveBeenCalled();
    expect(turnedBlack(await facts(12000, 'k1'))).toBe(0);
    expect(render).toHaveBeenCalledTimes(1);
  });
});
