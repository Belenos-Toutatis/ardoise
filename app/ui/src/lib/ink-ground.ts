/**
 * What lies under each stroke, and the colour it is drawn with there: the twin, for the screens, of `Ground` in
 * `crates/ardoise-render/src/look.rs`, which draws the thumbnails, the videos and the files (docs/questions.md Q29).
 *
 * - The paper and, in its rectangle, the background image: a stroke goes by what is under its first point (so that it
 *   keeps its colour while it grows and wherever it goes), a text frame or an equation by what is under the centre of
 *   its box. A worksheet placed on a landscape page leaves half of it uncovered: one page holds both.
 * - An image counts as its mean colour, taken once. Rust mixes the image's own mean with the paper; here the background
 *   comes as one picture made by Rust (paper, template, texture, image), whose part under the image is averaged
 *   (`meanColor`). Near the thresholds the two may differ a little.
 *
 * White ink is drawn black where the page is light and it is meant to be read: chalk (the blackboard is off, a
 * worksheet covers the slate), and any ink that the note's own background shows, once that background is left out. Not
 * the rest: white ballpoint on white paper or on a worksheet is correction fluid, on kraft paper or on a dark photo it
 * can be read.
 */
import type { Vec } from './editor/geometry';
import type { Tool } from './ink';
import type { Background, ImageRect, PageSize, Paper, Rgba } from './note';

export type Rgb = readonly [number, number, number];

/** Paper colours of `ardoise-render/src/background.rs`. */
const PAPERS: Record<Exclude<Paper, { custom: Rgba }>, Rgb> = {
  white: [255, 255, 255],
  cream: [250, 244, 226],
  kraft: [206, 174, 128],
  slate: [42, 50, 48],
};

/** Under this luminance (0 to 255), a part of the page is dark. */
const DARK_UNDER = 110;
/** From this luminance on, an image is light: a photo of a sheet of paper is grey, a page full of text greyer still. */
const LIGHT_IMAGE_FROM = 150;
/** From this value on in each of red, green and blue, a paper or an ink is light (kraft paper is not). */
const LIGHT_FROM = 200;

/** Opaque colour of `paper` (a custom colour with alpha over white), as in the renderer. */
export function paperRgb(paper: Paper): [number, number, number] {
  if (typeof paper === 'string') return [...(PAPERS[paper] ?? PAPERS.white)];
  const c = paper.custom;
  const over = (v: number) => Math.round((v * c.a + 255 * (255 - c.a)) / 255);
  return [over(c.r), over(c.g), over(c.b)];
}

function luminance([r, g, b]: Rgb): number {
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function isLight(r: number, g: number, b: number): boolean {
  return r >= LIGHT_FROM && g >= LIGHT_FROM && b >= LIGHT_FROM;
}

/** A part of the page where the ink lies on one colour. */
export interface GroundZone {
  readonly rgb: Rgb;
  /** White ink cannot be read there. */
  readonly light: boolean;
  /** The highlighter lightens there, the selection has its light colours. */
  readonly dark: boolean;
}

function paperZone(rgb: Rgb): GroundZone {
  return { rgb, light: isLight(...rgb), dark: luminance(rgb) < DARK_UNDER };
}

function imageZone(rgb: Rgb): GroundZone {
  return { rgb, light: luminance(rgb) >= LIGHT_IMAGE_FROM, dark: luminance(rgb) < DARK_UNDER };
}

/** A page without its background: white, as the paper it is printed on or the document it goes in. */
const NOTHING = paperZone(PAPERS.white);

/** What lies under the ink of a page. Made once and asked for each stroke: nothing is allocated then. */
export interface InkGround {
  readonly paper: GroundZone;
  /** Where the background image is, and what it makes of the paper; null without one. */
  readonly rect: ImageRect | null;
  readonly image: GroundZone;
  /** The background is drawn. Otherwise the ink is on white, but what it was written on still counts. */
  readonly drawn: boolean;
  /** Changes with everything above: part of the key of what is drawn on this ground. */
  readonly key: string;
}

function ground(paper: GroundZone, rect: ImageRect | null, image: GroundZone, drawn: boolean): InkGround {
  const where = rect ? [rect.x, rect.y, rect.width, rect.height, ...image.rgb] : [];
  return { paper, rect, image, drawn, key: [...paper.rgb, drawn, ...where].join(',') };
}

function samePaper(a: Paper, b: Paper): boolean {
  if (typeof a === 'string' || typeof b === 'string') return a === b;
  const [c, d] = [a.custom, b.custom];
  return c.r === d.r && c.g === d.g && c.b === d.b && c.a === d.a;
}

function sameImage(of: InkGround, rect: ImageRect | null, tone: Rgb | null): boolean {
  if (!rect || !tone) return !of.rect;
  const [r, rgb] = [of.rect, of.image.rgb];
  return (
    !!r && r.x === rect.x && r.y === rect.y && r.width === rect.width && r.height === rect.height &&
    rgb[0] === tone[0] && rgb[1] === tone[1] && rgb[2] === tone[2]
  );
}

/** The last answer of `groundOf`. */
let last: { paper: Paper; ground: InkGround } | null = null;

/**
 * A note's paper with, where its background image is (`rect`), the mean colour `tone` (`meanColor`); the paper alone
 * without an image, or until its picture is there. The live canvases ask at every frame: the same answer, not a copy.
 */
export function groundOf(paper: Paper, rect: ImageRect | null = null, tone: Rgb | null = null): InkGround {
  if (last && samePaper(last.paper, paper) && sameImage(last.ground, rect, tone)) return last.ground;
  const under = paperZone(paperRgb(paper));
  const made = rect && tone ? ground(under, { ...rect }, imageZone(tone), true) : ground(under, null, NOTHING, true);
  last = { paper: typeof paper === 'string' ? paper : { custom: { ...paper.custom } }, ground: made };
  return made;
}

/** The same page drawn without its background (an export or a print « sans le fond »). */
export function withoutBackground(of: InkGround): InkGround {
  return ground(of.paper, of.rect, of.image, false);
}

/** What the note itself puts under the point `at` of the page (none: nowhere, so in no image), drawn or not. */
function ownZone({ paper, rect, image }: InkGround, at: Vec | undefined): GroundZone {
  if (!rect || !at) return paper;
  const inside = at.x >= rect.x && at.x < rect.x + rect.width && at.y >= rect.y && at.y < rect.y + rect.height;
  return inside ? image : paper;
}

/** What is under the point `at` of the page. */
export function zoneAt(ground: InkGround, at: Vec | undefined): GroundZone {
  return ground.drawn ? ownZone(ground, at) : NOTHING;
}

/** What is under the centre of `box`: for what is drawn over a part of the page (a selection's frame, a text frame). */
export function zoneUnder(ground: InkGround, box: { x: number; y: number; width: number; height: number }): GroundZone {
  return zoneAt(ground, { x: box.x + box.width / 2, y: box.y + box.height / 2 });
}

const BLACK: Rgba = { r: 0, g: 0, b: 0, a: 255 };

/**
 * The colour `color` is drawn with at the point `at`: the ink's, or black for light ink. `tool` null: typed text or an
 * equation, at the centre of its box.
 */
export function inkColor(ground: InkGround, tool: Tool | null, color: Rgba, at: Vec | undefined): Rgba {
  if (tool === 'highlighter' || !isLight(color.r, color.g, color.b) || !zoneAt(ground, at).light) return color;
  if (tool !== 'chalk' && ownZone(ground, at).light) return color;
  return color.a === 255 ? BLACK : { ...BLACK, a: color.a };
}

/** The colour of a stroke, written or being written: `inkColor` at its first point. */
export function strokeInk(ground: InkGround, stroke: { tool: Tool; color: Rgba; points: readonly Vec[] }): Rgba {
  return inkColor(ground, stroke.tool, stroke.color, stroke.points[0]);
}

/** The background drawn: the page's own, or slate paper while the blackboard is on. */
export function effectiveBackground(background: Background, board: boolean): Background {
  return board && background.paper !== 'slate' ? { ...background, paper: 'slate' } : background;
}

/** The background image drawn: the page's own, or none while the blackboard is on, which hides it. */
export function effectiveImage<T>(image: T | null | undefined, board: boolean): T | null {
  return board ? null : (image ?? null);
}

/** Side of the canvas a picture is averaged on, pixels. */
const SAMPLE = 64;

/**
 * The mean colour of a page's background `picture` where its image is (`rect`, in the units of `page`; the part of it
 * on the page); null when the image is outside the page, or the picture cannot be read (no 2D canvas, as in jsdom).
 */
export function meanColor(picture: CanvasImageSource, page: PageSize, rect: ImageRect): Rgb | null {
  const left = Math.max(0, rect.x);
  const top = Math.max(0, rect.y);
  const width = Math.min(page.width, rect.x + rect.width) - left;
  const height = Math.min(page.height, rect.y + rect.height) - top;
  if (typeof document === 'undefined' || !(width > 0) || !(height > 0)) return null;
  try {
    const canvas = document.createElement('canvas');
    canvas.width = SAMPLE;
    canvas.height = SAMPLE;
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    if (!ctx) return null;
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(0, 0, SAMPLE, SAMPLE);
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';
    // The whole picture, so large that the part wanted covers the canvas.
    const [across, down] = [SAMPLE / width, SAMPLE / height];
    ctx.drawImage(picture, -left * across, -top * down, page.width * across, page.height * down);
    const { data } = ctx.getImageData(0, 0, SAMPLE, SAMPLE);
    const sum = [0, 0, 0];
    for (let i = 0; i < data.length; i += 4) for (let c = 0; c < 3; c += 1) sum[c] += data[i + c];
    const mean = (c: number) => Math.round(sum[c] / (SAMPLE * SAMPLE));
    return [mean(0), mean(1), mean(2)];
  } catch {
    return null;
  }
}

/** `meanColor` of the picture at `url` (the editor's rendered background, which an SVG image shows); null when it cannot be read. */
export function pictureTone(url: string, page: PageSize, rect: ImageRect): Promise<Rgb | null> {
  if (typeof Image === 'undefined') return Promise.resolve(null);
  return new Promise((resolve) => {
    const image = new Image();
    image.onload = () => resolve(meanColor(image, page, rect));
    image.onerror = () => resolve(null);
    image.src = url;
  });
}
