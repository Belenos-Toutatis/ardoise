// White ink (the chalk of the blackboard) comes out black where its dark paper is left out (`lib/ink-ground.ts`): what
// the export and print dialogs need to say so.
import { api } from './api';
import { exportFacts } from './export-options';
import type { ExportFacts, ExportSource } from './note';

/** What an export or a print needs to know of the notes of `sources` that can be read, those in memory first. */
export async function factsOf(sources: ExportSource[]): Promise<ExportFacts[]> {
  const inMemory = sources.flatMap((source) => (source.note ? [exportFacts(source.note)] : []));
  const paths = sources.flatMap((source) => (source.note ? [] : [source.path]));
  const read = paths.length > 0 ? await api.exportFacts(paths) : [];
  return [...inMemory, ...read.filter((note) => note !== null)];
}

/** How many of these notes have white ink that comes out black without their paper. */
export function turnedBlack(facts: ExportFacts[]): number {
  return facts.filter((note) => note.whiteTurnsBlack).length;
}
