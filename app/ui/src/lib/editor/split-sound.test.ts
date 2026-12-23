// The sound shared by a split, with the numbers of `crates/ardoise-media/src/narration/split/tests.rs`.
import { describe, expect, it } from 'vitest';
import type { Stroke } from '../note';
import type { NarrationInfo } from '../video';
import { SOUND_OVERLAP, soundInstant, soundTimeline, splitSound } from './split-sound';
import { note } from './test-fixtures';

/** A stroke with a sample every 10 ms from `from` to `to`. */
function written(from: number, to: number): Stroke {
  return {
    tool: 'ballpoint',
    color: { r: 0, g: 0, b: 0, a: 255 },
    width: 60,
    layer: 0,
    points: Array.from({ length: (to - from) / 10 + 1 }, (_, i) => ({ x: 1000 + i, y: 1000, pressure: 0.5, t: from + i * 10 })),
  };
}

const inNoteTime = (startMs: number, durationMs: number): NarrationInfo => ({ durationMs, base: 'note', speed: 1, maxPauseMs: null, startMs });

describe('the sound shared by a split', () => {
  it('goes to the cut plus the overlap, and from the cut less the overlap', () => {
    const sound = inNoteTime(1000, 20_000);
    expect(splitSound(sound, 9000, 0)).toEqual({ kept: 8000, moved: 12_000, shared: 0 });
    expect(splitSound(sound, 9000, 2000)).toEqual({ kept: 10_000, moved: 14_000, shared: 4000 });
    // Never beyond the sound's own ends.
    expect(splitSound(sound, 9000, 10_000)).toEqual({ kept: 18_000, moved: 20_000, shared: 18_000 });
  });

  it('leaves one note without sound when the cut is outside it', () => {
    expect(splitSound(inNoteTime(10_000, 3000), 50_000, 2000)).toEqual({ kept: 3000, moved: 0, shared: 0 });
    expect(splitSound(inNoteTime(60_000, 3000), 50_000, 2000)).toEqual({ kept: 0, moved: 3000, shared: 0 });
    // Within the overlap of its end: a few words in both.
    expect(splitSound(inNoteTime(46_500, 3000), 50_000, 2000)).toEqual({ kept: 3000, moved: 1500, shared: 1500 });
  });

  it('takes the instant of a narration of a replay through its speed and its cut pauses', () => {
    const source = note([written(1000, 2000), written(10_000, 12_000), written(30_000, 31_000), written(40_000, 41_000)]);
    const sound: NarrationInfo = { durationMs: 6000, base: 'replay', speed: 2, maxPauseMs: 500, startMs: 0 };
    const cut = soundInstant(sound, 20_000, soundTimeline(source, sound));
    expect(cut).toBeCloseTo(2250, 6);
    expect(splitSound(sound, cut, 500)).toEqual({ kept: 2750, moved: 4250, shared: 1000 });
  });

  it('needs no replay for a narration in note time', () => {
    const sound = inNoteTime(0, 1000);
    expect(soundTimeline(note([written(0, 100)]), sound)).toBeNull();
    expect(soundInstant(sound, 1234, null)).toBe(1234);
  });

  it('starts at two seconds, from none to ten by half seconds', () => {
    expect(SOUND_OVERLAP).toEqual({ min: 0, max: 10_000, step: 500, initial: 2000 });
  });
});
