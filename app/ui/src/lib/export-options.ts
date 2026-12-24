/** The export dialog's choices, remembered on this computer between two exports. */
import type { Vec } from './editor/geometry';
import { objectCentre } from './editor/objects';
import type { Tool } from './ink';
import { groundOf, inkColor, withoutBackground, type InkGround, type Rgb } from './ink-ground';
import { isDrawnObject, isTextObject, type ExportFacts, type ExportFormat, type ExportOptions, type Note, type PageSize, type Rgba } from './note';

export const DPI_CHOICES = [96, 150, 300] as const;
export const FORMATS: readonly ExportFormat[] = ['png', 'jpg', 'webp', 'svg', 'pdf'];

/** Largest side of an exported image, in pixels (the renderer refuses more: `imageTooLarge`). */
export const MAX_IMAGE_SIDE = 16_384;
/** Largest side of a WebP image: the format stores sizes on 14 bits. */
export const MAX_WEBP_SIDE = 16_383;
/** Device units (10 µm) in an inch. */
const UNITS_PER_INCH = 2540;

/** Side in pixels of a page side of `units` device units at `dpi`, as the renderer rounds it. */
export function imageSide(units: number, dpi: number): number {
  return Math.round((units / UNITS_PER_INCH) * dpi);
}

/** Whether the image of every page at `dpi` stays within the largest side of `format` on both sides. */
export function dpiFits(pages: readonly PageSize[], dpi: number, format?: ExportFormat): boolean {
  const max = format === 'webp' ? MAX_WEBP_SIDE : MAX_IMAGE_SIDE;
  return pages.every((page) => imageSide(page.width, dpi) <= max && imageSide(page.height, dpi) <= max);
}

/** The formats made of pixels: they have a resolution. */
export function isRaster(format: ExportFormat): boolean {
  return format === 'png' || format === 'jpg' || format === 'webp';
}

/** The first of `candidates` (best first) whose image fits; null when none does. */
export function largestFittingDpi(
  pages: readonly PageSize[],
  candidates: readonly number[],
  format?: ExportFormat,
): number | null {
  return candidates.find((dpi) => dpiFits(pages, dpi, format)) ?? null;
}

/** What SVG and PDF do with the note's layers (`ExportOptions.layers`). */
export type LayerChoice = 'separate' | 'merged';

/** The formats that can keep the layers apart: SVG (Inkscape layers) and PDF (optional content). */
export type LayeredFormat = 'svg' | 'pdf';

export function hasLayers(format: ExportFormat): format is LayeredFormat {
  return format === 'svg' || format === 'pdf';
}

export interface ExportChoice {
  format: ExportFormat;
  options: ExportOptions;
  /** One remembered choice per format: their defaults differ (SVG separate, PDF merged, as before the choice existed). */
  layers: Record<LayeredFormat, LayerChoice>;
}

export const DEFAULT_CHOICE: ExportChoice = {
  format: 'png',
  options: { dpi: 150, background: true, quality: 90, pdfPage: 'actual' },
  layers: { svg: 'separate', pdf: 'merged' },
};

const KEY = 'ardoise.export';

function defaults(): ExportChoice {
  return { format: DEFAULT_CHOICE.format, options: { ...DEFAULT_CHOICE.options }, layers: { ...DEFAULT_CHOICE.layers } };
}

/** The remembered choice, or the default when nothing valid is stored (or storage is blocked). */
export function loadChoice(): ExportChoice {
  try {
    const stored = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<ExportChoice> | null;
    const o = stored?.options;
    if (!stored || !o || !FORMATS.includes(stored.format as ExportFormat)) return defaults();
    const fallback = DEFAULT_CHOICE.options;
    // A choice stored before the layers existed has none; any word but the two reads the default.
    const word = (format: LayeredFormat): LayerChoice => {
      const value = (stored.layers as Partial<Record<LayeredFormat, unknown>> | undefined)?.[format];
      return value === 'separate' || value === 'merged' ? value : DEFAULT_CHOICE.layers[format];
    };
    return {
      format: stored.format as ExportFormat,
      options: {
        dpi: (DPI_CHOICES as readonly number[]).includes(o.dpi) ? o.dpi : fallback.dpi,
        background: typeof o.background === 'boolean' ? o.background : fallback.background,
        quality: Number.isInteger(o.quality) && o.quality >= 1 && o.quality <= 100 ? o.quality : fallback.quality,
        pdfPage: o.pdfPage === 'a4' ? 'a4' : 'actual',
      },
      layers: { svg: word('svg'), pdf: word('pdf') },
    };
  } catch {
    return defaults();
  }
}

export function saveChoice(choice: ExportChoice): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(choice));
  } catch {
    // Nothing to remember it with: the next export starts from the defaults.
  }
}

/** What an export draws of a note: a stroke, a text frame or an equation (`tool` null), where its colour is decided. */
interface Drawn {
  layer: number;
  tool: Tool | null;
  color: Rgba;
  at: Vec;
}

function drawnOf(note: Note): Drawn[] {
  return [
    ...note.strokes
      .filter((stroke) => stroke.points.length > 0)
      .map(({ layer, tool, color, points }) => ({ layer, tool, color, at: points[0] })),
    ...(note.objects ?? [])
      .filter(isDrawnObject)
      .filter((object) => !isTextObject(object) || object.text.trim() !== '')
      .map((object) => ({ layer: object.layer, tool: null, color: object.color, at: objectCentre(object) })),
  ];
}

const isShown = (note: Note) => (drawn: Drawn) => note.layers[drawn.layer]?.visible ?? true;

/**
 * Whether `drawn` comes out black once `ground` is left out, while it is not on it: white ink that can be read on a dark
 * paper, on kraft or on a dark photo (`Drawn::turns_black` in `notes.rs`).
 */
function turnsBlack(ground: InkGround, { tool, color, at }: Drawn): boolean {
  return inkColor(ground, tool, color, at) === color && inkColor(withoutBackground(ground), tool, color, at) !== color;
}

/**
 * Whether the answer of `whiteTurnsBlack` depends on how light the note's image is: some white ink is over the image,
 * and none beside it has the answer already (`white_turns_black` in `notes.rs`, which decodes the image only then).
 */
export function whiteInkNeedsTone(note: Note): boolean {
  const rect = note.backgroundImage?.rect;
  if (!rect) return false;
  const shown = drawnOf(note).filter(isShown(note));
  // The answers for the darkest image and for the lightest one: the same when nothing depends on it.
  const says = (tone: Rgb) => shown.some((drawn) => turnsBlack(groundOf(note.background.paper, rect, tone), drawn));
  return says([0, 0, 0]) && !says([255, 255, 255]);
}

/**
 * Whether some of what an export draws of `note` is white on its page and comes out black without its background: what
 * `api.whiteTurnsBlack` tells of a note of the library. `tone`: the mean colour of the page where its image is
 * (`PaperPicture.tone`), which `whiteInkNeedsTone` asks for; without it, the image counts for nothing.
 */
export function whiteTurnsBlack(note: Note, tone: Rgb | null = null): boolean {
  const ground = groundOf(note.background.paper, note.backgroundImage?.rect, tone);
  return drawnOf(note)
    .filter(isShown(note))
    .some((one) => turnsBlack(ground, one));
}

/** What `api.exportFacts` tells of a note of the library, for a note in memory (`export_facts_of` in Rust). */
export function exportFacts(note: Note): ExportFacts {
  const drawn = drawnOf(note);
  const shown = drawn.filter(isShown(note));
  return {
    page: note.page,
    visibleLayers: new Set(shown.map(({ layer }) => layer)).size,
    hiddenContent: shown.length < drawn.length,
  };
}

/** File name of a note's export: the note file's name without `.ardoise`. */
export function exportStem(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? path;
  return name.replace(/\.ardoise$/i, '') || name;
}

/** How long the text export's Markdown and Word buttons wait for the drawings search, in milliseconds (tests change it). */
export const drawingCheck = { limitMs: 5000 };
