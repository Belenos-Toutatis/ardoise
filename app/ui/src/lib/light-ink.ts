// Light ink (the chalk of the blackboard) is only visible on its dark paper: what the export and print dialogs need to
// warn when the paper is left out.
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

/** How many of these notes have light ink on dark paper: without the paper, on white, that ink is not visible. */
export function lostOnWhite(facts: ExportFacts[]): number {
  return facts.filter((note) => note.darkPaper && note.lightInk).length;
}
