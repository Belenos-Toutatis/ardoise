/**
 * What lies under the ink, and the colour the ink is drawn with on it: the twin, for the screens, of `Ground` in
 * `crates/ardoise-render/src/look.rs`, which draws the thumbnails, the videos and the files (docs/questions.md Q29).
 *
 * - The tone: the paper's colour or, with an image over it, the mean colour of the page's background. Rust mixes the
 *   image's mean with the paper; here the background comes as one picture made by Rust (paper, template, texture,
 *   image), whose mean is taken once (`meanColor`). Near the threshold the two may differ a little.
 * - Whether the note's own paper is dark, whatever covers it or replaces it.
 *
 * White chalk, and any white ink of a page with dark paper, is drawn black where what is under it is white: the
 * blackboard is off, a worksheet covers the slate. Not the rest: white ink on white paper is correction fluid, white
 * ink on kraft paper or on a dark photo is readable.
 */
import type { Tool } from './ink';
import type { Background, Paper, Rgba } from './note';

export type Rgb = readonly [number, number, number];

/** Paper colours of `ardoise-render/src/background.rs`. */
const PAPERS: Record<Exclude<Paper, { custom: Rgba }>, Rgb> = {
  white: [255, 255, 255],
  cream: [250, 244, 226],
  kraft: [206, 174, 128],
  slate: [42, 50, 48],
};

/** Under this luminance (0 to 255), the ground is dark. */
const DARK_UNDER = 110;
/** From this value on in each of red, green and blue, a colour is near white. */
const LIGHT_FROM = 200;

/** Opaque colour of `paper` (a custom colour with alpha over white), as in the renderer. */
export function paperRgb(paper: Paper): [number, number, number] {
  if (typeof paper === 'string') return [...(PAPERS[paper] ?? PAPERS.white)];
  const c = paper.custom;
  const over = (v: number) => Math.round((v * c.a + 255 * (255 - c.a)) / 255);
  return [over(c.r), over(c.g), over(c.b)];
}

function isDarkRgb([r, g, b]: Rgb): boolean {
  return 0.2126 * r + 0.7152 * g + 0.0722 * b < DARK_UNDER;
}

function isLightRgb(rgb: Rgb): boolean {
  return rgb.every((v) => v >= LIGHT_FROM);
}

/** Dark paper (slate, dark custom colours). */
export function isDarkPaper(paper: Paper): boolean {
  return isDarkRgb(paperRgb(paper));
}

/** What lies under the ink. */
export interface InkGround {
  tone: Rgb;
  /** The note's own paper is dark. */
  darkPaper: boolean;
}

/** `paper` with `tone` over it: the mean colour of a background with an image; null, the paper alone. */
export function groundOf(paper: Paper, tone: Rgb | null = null): InkGround {
  return { tone: tone ?? paperRgb(paper), darkPaper: isDarkPaper(paper) };
}

/** `paper` left out (an export or a print without its background): white, as the ink's document. */
export function groundWithoutPaper(paper: Paper): InkGround {
  return groundOf(paper, PAPERS.white);
}

/** A dark ground: light ink, a screened highlighter, the light colours of the selection. */
export function isDarkGround(ground: InkGround): boolean {
  return isDarkRgb(ground.tone);
}

/** The colour `color` is drawn with on `ground`: the ink's, or black for light ink. `tool` null: typed text, an equation. */
export function inkColor(ground: InkGround, tool: Tool | null, color: Rgba): Rgba {
  const turned = tool !== 'highlighter' && (tool === 'chalk' || ground.darkPaper);
  return turned && isLightRgb([color.r, color.g, color.b]) && isLightRgb(ground.tone) ? { r: 0, g: 0, b: 0, a: color.a } : color;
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

/** The mean colour of `image` over white; null when it cannot be read (no 2D canvas, as in jsdom). */
export function meanColor(image: CanvasImageSource): Rgb | null {
  if (typeof document === 'undefined') return null;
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
    ctx.drawImage(image, 0, 0, SAMPLE, SAMPLE);
    const { data } = ctx.getImageData(0, 0, SAMPLE, SAMPLE);
    const sum = [0, 0, 0];
    for (let i = 0; i < data.length; i += 4) for (let c = 0; c < 3; c += 1) sum[c] += data[i + c];
    const mean = (c: number) => Math.round(sum[c] / (SAMPLE * SAMPLE));
    return [mean(0), mean(1), mean(2)];
  } catch {
    return null;
  }
}

/** The mean colour of the picture at `url` (the editor's rendered background, which an SVG image shows); null when it cannot be read. */
export function pictureTone(url: string): Promise<Rgb | null> {
  if (typeof Image === 'undefined') return Promise.resolve(null);
  return new Promise((resolve) => {
    const image = new Image();
    image.onload = () => resolve(meanColor(image));
    image.onerror = () => resolve(null);
    image.src = url;
  });
}
