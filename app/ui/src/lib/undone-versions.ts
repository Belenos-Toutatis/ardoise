/**
 * Chaining undos on one note (`docs/design/interface.md`, "Undoing in the library"). An action of the library remembers the
 * version of the file it wrote (its path and its stamp), and its undo goes only over that version: a note changed by
 * someone else since is left alone. But undoing a newer action of the same note rewrites the file too, or moves it: the
 * older action would then take Ardoise's own undo for a change made by someone else.
 *
 * So each undo hands over: what the file was before the action it undid is now what the undo wrote. Only what an undo
 * wrote over the version it expected is handed over; any other change of the file breaks the chain, and the older undo
 * is refused as before.
 */
import type { FileStamp } from './note';

/** One version of a note's file. */
export interface NoteVersion {
  path: string;
  stamp: FileStamp;
}

const keyOf = ({ path, stamp }: NoteVersion) =>
  `${path}|${stamp.modified.secs_since_epoch}.${stamp.modified.nanos_since_epoch}|${stamp.len}`;

export class UndoneVersions {
  #next = new Map<string, NoteVersion>();

  /** An undo put the note back to what it was in `before`, and its file is now `now`. */
  handOver(before: NoteVersion, now: NoteVersion): void {
    // `now` is what the disk holds: nothing follows it (which also keeps the chains free of loops).
    this.#next.delete(keyOf(now));
    if (keyOf(before) !== keyOf(now)) this.#next.set(keyOf(before), { path: now.path, stamp: now.stamp });
  }

  /** The version that stands for `version` after the undos made since: itself when none did. */
  latest(version: NoteVersion): NoteVersion {
    let found = version;
    for (let next = this.#next.get(keyOf(found)); next; next = this.#next.get(keyOf(found))) found = next;
    return { path: found.path, stamp: found.stamp };
  }
}
