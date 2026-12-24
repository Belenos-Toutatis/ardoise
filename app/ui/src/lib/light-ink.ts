// White ink (the chalk of the blackboard) comes out black where its dark paper is left out (`lib/ink-ground.ts`): what
// the export and print dialogs need to say so.
import { api } from './api';
import { exportFacts, factsNeedTone } from './export-options';
import { pictureTone } from './ink-ground';
import type { ExportFacts, ExportSource, Note } from './note';

/** Width the background of a note in memory is rendered at to know how light its image is, pixels. */
const TONE_PX = 256;

/** The facts of a note in memory, its image looked at when they depend on it (`imageKey`: its staged pixels). */
async function factsInMemory(note: Note, imageKey: string | undefined): Promise<ExportFacts> {
  const image = note.backgroundImage;
  if (!image || !imageKey || !factsNeedTone(note)) return exportFacts(note);
  try {
    const url = await api.renderBackground(note.page, note.background, TONE_PX, { image, key: imageKey });
    return exportFacts(note, await pictureTone(url, note.page, image.rect));
  } catch {
    // An image that cannot be drawn: the export has the paper alone.
    return exportFacts(note);
  }
}

/** What an export or a print needs to know of the notes of `sources` that can be read, those in memory first. */
export async function factsOf(sources: ExportSource[]): Promise<ExportFacts[]> {
  const inMemory = await Promise.all(sources.flatMap(({ note, imageKey }) => (note ? [factsInMemory(note, imageKey)] : [])));
  const paths = sources.flatMap((source) => (source.note ? [] : [source.path]));
  const read = paths.length > 0 ? await api.exportFacts(paths) : [];
  return [...inMemory, ...read.filter((note) => note !== null)];
}

/** How many of these notes have white ink that comes out black without their paper. */
export function turnedBlack(facts: ExportFacts[]): number {
  return facts.filter((note) => note.whiteTurnsBlack).length;
}
