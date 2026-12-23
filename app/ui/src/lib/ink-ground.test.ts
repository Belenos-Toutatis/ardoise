// @vitest-environment jsdom
// The colour of the ink for what lies under it: the same rule and the same cases as `look.rs` in Rust.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { TOOLS, type Tool } from './ink';
import {
  effectiveBackground,
  effectiveImage,
  groundOf,
  groundWithoutPaper,
  inkColor,
  isDarkGround,
  isDarkPaper,
  meanColor,
  paperRgb,
  pictureTone,
  type InkGround,
} from './ink-ground';
import { FakeContext } from './live-fake-canvas';
import type { Background, Paper, Rgba } from './note';

const WHITE: Rgba = { r: 255, g: 255, b: 255, a: 128 };
const BLACK: Rgba = { r: 0, g: 0, b: 0, a: 128 };
const NIGHT: Paper = { custom: { r: 16, g: 32, b: 64, a: 255 } };

/** Whether the white ink of `tool` (null: typed text, an equation) is drawn black, its alpha kept. */
function turned(ground: InkGround, tool: Tool | null): boolean {
  const drawn = inkColor(ground, tool, WHITE);
  expect([WHITE, BLACK]).toContainEqual(drawn);
  return drawn.r === 0;
}

afterEach(() => {
  FakeContext.pixel = null;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('papers and grounds', () => {
  it('knows the colour of the papers, and the dark ones', () => {
    expect(paperRgb({ custom: { r: 0, g: 0, b: 0, a: 0 } })).toEqual([255, 255, 255]);
    expect(isDarkPaper('slate')).toBe(true);
    expect(isDarkPaper('kraft')).toBe(false);
    expect(isDarkPaper(NIGHT)).toBe(true);
    // A caller that changes what it got changes no paper.
    paperRgb('cream')[0] = 0;
    expect(paperRgb('cream')).toEqual([250, 244, 226]);
  });

  it('is dark or light by the tone of what covers the paper', () => {
    expect(isDarkGround(groundOf('slate'))).toBe(true);
    expect(isDarkGround(groundOf('slate', [250, 250, 250]))).toBe(false);
    expect(isDarkGround(groundOf('white', [30, 30, 50]))).toBe(true);
    expect(groundOf('slate', [250, 250, 250]).darkPaper).toBe(true);
  });

  it('puts slate under the blackboard, and hides the image', () => {
    const cream: Background = { paper: 'cream', template: 'seyes', texture: true };
    expect(effectiveBackground(cream, true)).toEqual({ paper: 'slate', template: 'seyes', texture: true });
    expect(effectiveBackground(cream, false)).toBe(cream);
    const image = { name: 'fiche.pdf' };
    expect(effectiveImage(image, false)).toBe(image);
    expect(effectiveImage(image, true)).toBeNull();
    expect(effectiveImage(undefined, false)).toBeNull();
  });
});

describe('white ink', () => {
  it('is black for the chalk on a light page, white on slate', () => {
    for (const ground of [groundOf('white'), groundOf('cream'), groundWithoutPaper('slate'), groundOf('slate', [248, 249, 250])]) {
      expect(turned(ground, 'chalk')).toBe(true);
    }
    expect(turned(groundOf('slate'), 'chalk')).toBe(false);
    // The coloured chalks keep their colour, the light greys do not.
    const chalk = (r: number, g: number, b: number) => inkColor(groundOf('white'), 'chalk', { r, g, b, a: 255 });
    expect(chalk(255, 240, 154)).toEqual({ r: 255, g: 240, b: 154, a: 255 });
    expect(chalk(255, 255, 199)).toEqual({ r: 255, g: 255, b: 199, a: 255 });
    expect(chalk(230, 226, 214)).toEqual({ r: 0, g: 0, b: 0, a: 255 });
  });

  it('is black for every ink of a dark paper left out or covered, but the highlighter', () => {
    for (const ground of [groundWithoutPaper('slate'), groundWithoutPaper(NIGHT), groundOf('slate', [240, 240, 240])]) {
      for (const tool of TOOLS) expect(turned(ground, tool), tool).toBe(tool !== 'highlighter');
      expect(turned(ground, null)).toBe(true);
    }
    for (const tool of TOOLS) expect(turned(groundOf('slate'), tool), tool).toBe(false);
  });

  it('stays white on white paper: a white ballpoint is correction fluid', () => {
    for (const paper of ['white', 'cream'] as const) {
      for (const tool of ['ballpoint', 'brush', null] as (Tool | null)[]) {
        expect(turned(groundOf(paper), tool)).toBe(false);
        expect(turned(groundWithoutPaper(paper), tool)).toBe(false);
      }
    }
  });

  it('stays white on kraft paper, where it is readable', () => {
    const kraft = groundOf('kraft');
    expect(isDarkGround(kraft)).toBe(false);
    for (const tool of ['ballpoint', 'chalk', null] as (Tool | null)[]) expect(turned(kraft, tool)).toBe(false);
  });

  it('stays white on a dark photo, whatever the paper under it', () => {
    for (const paper of ['white', 'slate'] as const) {
      const photo = groundOf(paper, [70, 60, 90]);
      expect(isDarkGround(photo)).toBe(true);
      for (const tool of ['ballpoint', 'chalk', null] as (Tool | null)[]) expect(turned(photo, tool)).toBe(false);
    }
  });
});

describe('the mean colour of a picture', () => {
  const picture = { fake: 'picture' } as unknown as CanvasImageSource;

  it('is read from a small canvas, once drawn over white', () => {
    const contexts: FakeContext[] = [];
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => {
      const ctx = new FakeContext();
      contexts.push(ctx);
      return ctx as unknown as RenderingContext;
    });
    FakeContext.pixel = [200, 100, 50];
    expect(meanColor(picture)).toEqual([200, 100, 50]);
    const [white] = contexts[0].ops('fillRect');
    expect(white.fillStyle).toBe('#ffffff');
    const [, x, y, width, height] = contexts[0].ops('drawImage')[0].args;
    expect([x, y]).toEqual([0, 0]);
    expect(width).toBe(height);
    expect(width as number).toBeLessThanOrEqual(128);
  });

  it('is unknown where nothing can be read: the paper decides', async () => {
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
    expect(meanColor(picture)).toBeNull();
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => new FakeContext() as unknown as RenderingContext);
    expect(meanColor(picture)).toBeNull();
    class BrokenImage {
      onerror: (() => void) | null = null;
      set src(_: string) {
        queueMicrotask(() => this.onerror?.());
      }
    }
    vi.stubGlobal('Image', BrokenImage);
    expect(await pictureTone('data:image/png;base64,AA')).toBeNull();
  });
});
