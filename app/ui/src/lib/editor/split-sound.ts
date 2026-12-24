/**
 * What a split at an instant does with the note's narration when it is cut too (« Couper aussi le son »): how much of it
 * each note holds. The panel shows it before; Rust cuts the sound (`ardoise_media::split_narration`, the same rules,
 * docs/design/media.md), the browser stand-in moves its lengths.
 *
 * - The first sound runs from the start to the cut plus the overlap, the second from the cut less the overlap to the end:
 *   the passage around the cut is in both, together they are the whole sound.
 * - The cut is a note time. A narration in note time has the same clock; one recorded during a replay is in the time of
 *   that replay, the instant going through its speed and its cut pauses (`ReplayTimeline`).
 * - A side the cut leaves empty has no narration: the other note has the whole of it.
 */
import type { Note } from '../note';
import { ReplayTimeline } from '../replay';
import type { NarrationInfo } from '../video';

/** The overlap on each side of the cut: the slider's bounds, its step and its first value, milliseconds. */
export const SOUND_OVERLAP = { min: 0, max: 10_000, step: 500, initial: 2000 } as const;

/** The two sounds of a cut narration, milliseconds. */
export interface SoundSplit {
  /** Length of the sound that stays; 0 when the cut comes before the sound. */
  kept: number;
  /** Length of the new note's sound; 0 when the sound ends before the cut. */
  moved: number;
  /** Length of the passage that is in both. */
  shared: number;
}

/** Where note time `at` falls in the time of `narration`: `timeline` is the note's replay with its options. */
export function soundInstant(narration: NarrationInfo, at: number, timeline: ReplayTimeline | null): number {
  return narration.base === 'replay' && timeline ? timeline.toReplay(at) : at;
}

/** The replay of `note` a narration was recorded in; null for a narration in note time, which needs none. */
export function soundTimeline(note: Note, narration: NarrationInfo): ReplayTimeline | null {
  if (narration.base !== 'replay') return null;
  return new ReplayTimeline(note, { speed: narration.speed, maxPauseMs: narration.maxPauseMs });
}

/** Cuts `narration` at `cut` (an instant in its own time, `soundInstant`), `overlap` ms of it on each side being in both. */
export function splitSound(narration: Pick<NarrationInfo, 'startMs' | 'durationMs'>, cut: number, overlap: number): SoundSplit {
  const length = narration.durationMs;
  const within = (at: number) => Math.min(length, Math.max(0, at - narration.startMs));
  const kept = within(cut + overlap);
  const moved = length - within(cut - overlap);
  return { kept, moved, shared: Math.max(0, kept + moved - length) };
}
