// White ink (the white chalk of the blackboard) comes out black where the background it was read on is left out
// (`lib/ink-ground.ts`): what the export and print dialogs need to say so.
import { api } from './api';
import { exportFacts, whiteInkNeedsTone, whiteTurnsBlack } from './export-options';
import type { ExportFacts, ExportSource, Note } from './note';

/** Width the background of a note in memory is rendered at to know how light its image is, pixels. */
const TONE_PX = 256;

/** What an export needs to know of the notes of `sources` that can be read, those in memory first. No image is decoded. */
export async function factsOf(sources: ExportSource[]): Promise<ExportFacts[]> {
  const inMemory = sources.flatMap(({ note }) => (note ? [exportFacts(note)] : []));
  const paths = sources.flatMap((source) => (source.note ? [] : [source.path]));
  const read = paths.length > 0 ? await api.exportFacts(paths) : [];
  return [...inMemory, ...read.filter((note) => note !== null)];
}

/** Whether a note has white ink that comes out black without its background; its image is looked at only when it decides. */
async function turnsBlack({ path, note, imageKey }: ExportSource): Promise<boolean> {
  if (!note) return api.whiteTurnsBlack(path);
  const image = note.backgroundImage;
  if (!image || !imageKey || !whiteInkNeedsTone(note)) return whiteTurnsBlack(note);
  const { tone } = await api.renderBackground(note.page, note.background, TONE_PX, { image, key: imageKey });
  return whiteTurnsBlack(note, tone);
}

/**
 * The notes of a dialog whose white ink comes out black without their background. Rust may decode a photo for each: they
 * are asked one at a time, only while the dialog has a use for them, and each answer is kept as long as the dialog.
 */
export class WhiteInk {
  private readonly answers = new Map<Note | string, Promise<boolean>>();

  /** How many of `sources` they are; null once `signal` is aborted, no other note being asked then. */
  async count(sources: readonly ExportSource[], signal: AbortSignal): Promise<number | null> {
    let count = 0;
    for (const source of sources) {
      if (signal.aborted) return null;
      if (await this.ask(source)) count += 1;
    }
    return signal.aborted ? null : count;
  }

  private ask(source: ExportSource): Promise<boolean> {
    const key = source.note ?? source.path;
    let answer = this.answers.get(key);
    if (!answer) {
      // A note whose image cannot be drawn, or that cannot be read: nothing to say of it, the export says why.
      answer = turnsBlack(source).catch(() => false);
      this.answers.set(key, answer);
    }
    return answer;
  }
}
