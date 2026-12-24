// @vitest-environment jsdom
// The colour of the ink for what lies under it: the same rule and the same cases as `look.rs` in Rust.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { TOOLS, type Tool } from './ink';
import {
  effectiveBackground,
  effectiveImage,
  groundOf,
  inkColor,
  meanColor,
  paperRgb,
  pictureTone,
  strokeInk,
  withoutBackground,
  zoneAt,
  zoneUnder,
  type InkGround,
  type Rgb,
} from './ink-ground';
import { FakeContext } from './live-fake-canvas';
import type { Background, Paper, Rgba } from './note';

const WHITE: Rgba = { r: 255, g: 255, b: 255, a: 128 };
const BLACK: Rgba = { r: 0, g: 0, b: 0, a: 128 };
const NIGHT: Paper = { custom: { r: 16, g: 32, b: 64, a: 255 } };

/** An A4 page in landscape, and an A4 portrait worksheet as the import places it: whole, in the middle, half the page. */
const PAGE = { width: 29700, height: 21600 };
const SHEET = { x: 7213, y: 0, width: 15274, height: 21600 };
const ON_SHEET = { x: 12000, y: 5000 };
const IN_MARGIN = { x: 1500, y: 5000 };
/** `paper` with that worksheet, of this mean colour. */
const under = (paper: Paper, tone: Rgb) => groundOf(paper, SHEET, tone);

/** Whether the white ink of `tool` (null: typed text, an equation) is drawn black at `at`, its alpha kept. */
function turned(ground: InkGround, tool: Tool | null, at = ON_SHEET): boolean {
  const drawn = inkColor(ground, tool, WHITE, at);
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
    const dark = (paper: Paper) => zoneAt(groundOf(paper), IN_MARGIN).dark;
    expect([dark('slate'), dark('kraft'), dark(NIGHT)]).toEqual([true, false, true]);
    // A caller that changes what it got changes no paper.
    paperRgb('cream')[0] = 0;
    expect(paperRgb('cream')).toEqual([250, 244, 226]);
  });

  it('is dark or light by what is under the point: the image where it is, the paper around it', () => {
    const sheet = under('slate', [250, 250, 250]);
    expect(zoneAt(sheet, ON_SHEET)).toMatchObject({ dark: false, light: true, rgb: [250, 250, 250] });
    expect(zoneAt(sheet, IN_MARGIN)).toMatchObject({ dark: true, light: false, rgb: [42, 50, 48] });
    expect(zoneAt(under('white', [30, 30, 50]), ON_SHEET).dark).toBe(true);
    expect(zoneAt(under('white', [30, 30, 50]), IN_MARGIN).light).toBe(true);
    // Its first edges are in it, not its last ones; a stroke without a point is nowhere.
    expect(zoneAt(sheet, { x: SHEET.x, y: 0 }).light).toBe(true);
    expect(zoneAt(sheet, { x: SHEET.x + SHEET.width, y: 0 }).dark).toBe(true);
    expect(zoneAt(sheet, { x: ON_SHEET.x, y: SHEET.height }).dark).toBe(true);
    expect(zoneAt(sheet, undefined).dark).toBe(true);
    // A frame goes by its centre.
    expect(zoneUnder(sheet, { x: 5000, y: 100, width: 4000, height: 100 }).dark).toBe(true);
    expect(zoneUnder(sheet, { x: 5000, y: 100, width: 5000, height: 100 }).dark).toBe(false);
    // Without the background, all is white; without the tone of its picture, the image is not there yet.
    expect(zoneAt(withoutBackground(sheet), IN_MARGIN).light).toBe(true);
    expect(zoneAt(groundOf('slate', SHEET, null), ON_SHEET).dark).toBe(true);
  });

  it('gives the same answer at every frame, and another one when anything changes', () => {
    const night = () => ({ custom: { r: 16, g: 32, b: 64, a: 255 } });
    const first = groundOf(night(), { ...SHEET }, [250, 250, 250]);
    expect(groundOf(night(), { ...SHEET }, [250, 250, 250])).toBe(first);
    const others = [
      groundOf({ custom: { r: 17, g: 32, b: 64, a: 255 } }, SHEET, [250, 250, 250]),
      groundOf(night(), { ...SHEET, x: 0 }, [250, 250, 250]),
      groundOf(night(), SHEET, [250, 250, 249]),
      groundOf(night(), SHEET, null),
      withoutBackground(first),
    ];
    expect(new Set([first, ...others].map((ground) => ground.key)).size).toBe(6);
    expect(groundOf('white')).toBe(groundOf('white', SHEET, null));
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
    for (const ground of [groundOf('white'), groundOf('cream'), withoutBackground(groundOf('slate')), under('slate', [248, 249, 250])]) {
      expect(turned(ground, 'chalk')).toBe(true);
    }
    expect(turned(groundOf('slate'), 'chalk')).toBe(false);
    // The coloured chalks keep their colour, the light greys do not.
    const chalk = (r: number, g: number, b: number) => inkColor(groundOf('white'), 'chalk', { r, g, b, a: 255 }, IN_MARGIN);
    expect(chalk(255, 240, 154)).toEqual({ r: 255, g: 240, b: 154, a: 255 });
    expect(chalk(255, 255, 199)).toEqual({ r: 255, g: 255, b: 199, a: 255 });
    expect(chalk(230, 226, 214)).toEqual({ r: 0, g: 0, b: 0, a: 255 });
  });

  it('is black for the chalk on a worksheet as it is placed, and goes by the paper beside it', () => {
    // A clean page, a photo of one, a page full of text.
    for (const grey of [250, 180, 156]) {
      const both = (paper: Paper) => [IN_MARGIN, ON_SHEET].map((at) => turned(under(paper, [grey, grey, grey]), 'chalk', at));
      expect(both('slate')).toEqual([false, true]);
      expect(both('white')).toEqual([true, true]);
      expect(both('kraft')).toEqual([false, true]);
    }
    // Neither light nor dark: as it is.
    expect(turned(under('white', [130, 130, 130]), 'chalk')).toBe(false);
    // A paper of the grey of a sheet is not light.
    expect(turned(groundOf({ custom: { r: 180, g: 180, b: 180, a: 255 } }), 'chalk')).toBe(false);
  });

  it('stays white on a dark photo in the middle of a white page, black in its margins', () => {
    const photo = under('white', [50, 60, 40]);
    expect([IN_MARGIN, ON_SHEET].map((at) => turned(photo, 'chalk', at))).toEqual([true, false]);
    expect([IN_MARGIN, ON_SHEET].map((at) => turned(photo, 'ballpoint', at))).toEqual([false, false]);
    // Without the photo: the ballpoint of the margin hid something, the one of the photo was to be read.
    const bare = withoutBackground(photo);
    expect([IN_MARGIN, ON_SHEET].map((at) => turned(bare, 'ballpoint', at))).toEqual([false, true]);
  });

  it('is black without the slate, the kraft or the dark photo it was read on, but the highlighter', () => {
    for (const ground of [groundOf('slate'), groundOf(NIGHT), groundOf('kraft'), under('white', [70, 60, 90]), under('slate', [70, 60, 90])]) {
      for (const tool of [...TOOLS, null]) {
        expect(turned(ground, tool), `${ground.key} ${tool}`).toBe(false);
        expect(turned(withoutBackground(ground), tool), `${ground.key} ${tool}`).toBe(tool !== 'highlighter');
      }
    }
  });

  it('stays white for a white ballpoint on white paper or on a worksheet, whatever is under it: correction fluid', () => {
    for (const ground of [groundOf('white'), groundOf('cream'), under('white', [250, 250, 250]), under('slate', [250, 250, 250]), under('kraft', [180, 180, 180])]) {
      for (const tool of ['ballpoint', 'brush', null] as (Tool | null)[]) {
        expect(turned(ground, tool)).toBe(false);
        expect(turned(withoutBackground(ground), tool)).toBe(false);
      }
    }
    // Beside the worksheet, on the slate, it is there to be read.
    expect(turned(withoutBackground(under('slate', [250, 250, 250])), 'ballpoint', IN_MARGIN)).toBe(true);
  });

  it('goes by the first point of a stroke, being written or finished, wherever the stroke goes', () => {
    const sheet = under('slate', [250, 250, 250]);
    const across = Array.from({ length: 12 }, (_, i) => ({ x: 1500 + 1000 * i, y: 5000 }));
    const colour = (points: { x: number; y: number }[]) => strokeInk(sheet, { tool: 'chalk', color: WHITE, points }).r;
    for (const length of [1, 5, 12]) {
      expect(colour(across.slice(0, length))).toBe(255);
      expect(colour([...across].reverse().slice(0, length))).toBe(0);
    }
    expect(colour([])).toBe(255);
  });
});

describe('the mean colour of a picture', () => {
  const picture = { fake: 'picture' } as unknown as CanvasImageSource;

  it('is read from a small canvas over white, of the part of the page where the image is', () => {
    const contexts: FakeContext[] = [];
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => {
      const ctx = new FakeContext();
      contexts.push(ctx);
      return ctx as unknown as RenderingContext;
    });
    FakeContext.pixel = [200, 100, 50];
    expect(meanColor(picture, PAGE, SHEET)).toEqual([200, 100, 50]);
    const [white] = contexts[0].ops('fillRect');
    expect(white.fillStyle).toBe('#ffffff');
    /** The part of the page that the canvas shows. */
    const shown = (ctx: FakeContext) => {
      const [, x, y, width, height] = ctx.ops('drawImage')[0].args as number[];
      const [, , side] = ctx.ops('fillRect')[0].args as number[];
      expect(side).toBeLessThanOrEqual(128);
      const [across, down] = [PAGE.width / width, PAGE.height / height];
      return [-x * across, -y * down, side * across, side * down].map(Math.round);
    };
    expect(shown(contexts[0])).toEqual([7213, 0, 15274, 21600]);
    // An image that goes beyond the page: what is on the page.
    meanColor(picture, PAGE, { x: -5000, y: 10000, width: 15000, height: 30000 });
    expect(shown(contexts[1])).toEqual([0, 10000, 10000, 11600]);
    // Outside it, there is none.
    expect(meanColor(picture, PAGE, { x: 40000, y: 0, width: 1000, height: 1000 })).toBeNull();
    expect(contexts).toHaveLength(2);
  });

  it('is unknown where nothing can be read: the paper decides', async () => {
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
    expect(meanColor(picture, PAGE, SHEET)).toBeNull();
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => new FakeContext() as unknown as RenderingContext);
    expect(meanColor(picture, PAGE, SHEET)).toBeNull();
    class BrokenImage {
      onerror: (() => void) | null = null;
      set src(_: string) {
        queueMicrotask(() => this.onerror?.());
      }
    }
    vi.stubGlobal('Image', BrokenImage);
    expect(await pictureTone('data:image/png;base64,AA', PAGE, SHEET)).toBeNull();
  });
});
