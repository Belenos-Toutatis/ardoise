import { describe, expect, it } from 'vitest';
import { NarrationPlayback, narrationType, type AudioLike } from './narration-playback';

/** An audio element that only remembers what it was told. */
function fakeAudio(duration = 10) {
  const audio = {
    currentTime: 0,
    duration,
    ended: false,
    paused: true,
    plays: 0,
    pauses: 0,
    play() {
      this.paused = false;
      this.plays += 1;
      return Promise.resolve();
    },
    pause() {
      this.paused = true;
      this.pauses += 1;
    },
  };
  return audio as AudioLike & typeof audio;
}

/**
 * An audio element that plays: `run(ms)` lets time pass. As in the WebView, it ends where its data ends (`soundS`), even
 * when its `duration` says more; ended, it is paused, gives its `duration` as its position, and starts over if played.
 * Put at `lastPageS` or after, it finds no data and ends at once.
 */
function runningAudio(duration: number, soundS: number, lastPageS = Infinity) {
  let at = 0;
  let ended = false;
  let noData = false;
  return {
    duration,
    paused: true,
    plays: 0,
    /** Positions heard, seconds. */
    heard: [] as number[],
    get currentTime() {
      return ended ? duration : at;
    },
    set currentTime(s: number) {
      at = Math.min(s, duration);
      ended = at >= duration;
      noData = at >= lastPageS;
    },
    get ended() {
      return ended;
    },
    play() {
      if (ended) this.currentTime = 0;
      this.paused = false;
      this.plays += 1;
      return Promise.resolve();
    },
    pause() {
      this.paused = true;
    },
    run(ms: number) {
      if (this.paused) return;
      if (at < soundS && !noData) this.heard.push(at);
      at += ms / 1000;
      if (at >= soundS || noData) ended = this.paused = true;
    },
  };
}

/** A narration of `durationMs` from replay instant `startMs` on. */
const from = (startMs: number, durationMs = 10_000) => ({ startMs, durationMs });

describe('narration playback', () => {
  it('starts the sound with the replay and keeps it in step', () => {
    const audio = fakeAudio();
    const sync = new NarrationPlayback(audio, from(0));
    sync.sync(0, true);
    expect(audio.plays).toBe(1);
    expect(audio.paused).toBe(false);
    // The sound runs by itself: small differences are left alone.
    audio.currentTime = 1.02;
    sync.sync(1000, true);
    expect(audio.currentTime).toBe(1.02);
    expect(audio.plays).toBe(1);
    // A seek puts it back in place.
    sync.sync(6000, true);
    expect(audio.currentTime).toBe(6);
  });

  it('follows pause and seeking while paused', () => {
    const audio = fakeAudio();
    const sync = new NarrationPlayback(audio, from(0));
    sync.sync(2000, true);
    sync.sync(2500, false);
    expect(audio.paused).toBe(true);
    expect(audio.pauses).toBe(1);
    sync.sync(4000, false);
    expect(audio.currentTime).toBe(4);
    expect(audio.pauses).toBe(1);
    sync.sync(4000, true);
    expect(audio.paused).toBe(false);
    expect(audio.currentTime).toBe(4);
  });

  it('waits for a narration that starts after the replay and starts at once for one that began before it', () => {
    const late = fakeAudio();
    const afterwards = new NarrationPlayback(late, from(2000));
    afterwards.sync(500, true);
    expect(late.paused).toBe(true);
    expect(late.currentTime).toBe(0);
    afterwards.sync(2000, true);
    expect(late.paused).toBe(false);
    afterwards.sync(3500, true);
    expect(late.currentTime).toBe(1.5);

    const early = fakeAudio();
    const before = new NarrationPlayback(early, from(-1500));
    before.sync(0, true);
    expect(early.paused).toBe(false);
    expect(early.currentTime).toBe(1.5);
  });

  it('stops at the end of the sound, and tolerates sounds that refuse to start', async () => {
    const audio = fakeAudio(3);
    const sync = new NarrationPlayback(audio, from(0));
    sync.sync(2000, true);
    expect(audio.paused).toBe(false);
    sync.sync(3500, true);
    expect(audio.paused).toBe(true);
    expect(audio.currentTime).toBe(3);

    const refusing = fakeAudio();
    refusing.play = () => Promise.reject(new Error('NotAllowedError'));
    await expect(Promise.resolve(new NarrationPlayback(refusing, from(0)).sync(0, true))).resolves.toBeUndefined();
  });

  it.each([
    ['a sound cut with its note, whose element counts what is skipped before it', 1.9, 1.5],
    ['a whole sound, whose element is a few milliseconds longer', 1.5065, 1.5],
    ['an element shorter than the note says', 1.49, 1.49],
  ])('never starts over when the replay goes on after the end: %s', (_, duration, soundS) => {
    const audio = runningAudio(duration, soundS);
    const sync = new NarrationPlayback(audio, from(0, 1500));
    for (let at = 0; at < 3000; at += 16) {
      sync.sync(at, true);
      audio.run(16);
    }
    expect(audio.plays).toBe(1);
    expect(audio.heard.every((s, i) => i === 0 || s > audio.heard[i - 1])).toBe(true);
    expect(audio.heard.at(-1)).toBeGreaterThan(soundS - 0.04);
    // The replay taken up again from the start plays it again, from the start.
    sync.sync(0, true);
    audio.run(16);
    expect(audio.plays).toBe(2);
    expect(audio.heard.at(-1)).toBe(0);
  });

  it('is not started again and again when it is put back in place too near its end', () => {
    const audio = runningAudio(4.966, 4.564, 4.15);
    const sync = new NarrationPlayback(audio, from(0, 4564));
    // Played from half a second before the end, the sound starts 300 ms late: it is put where the replay is.
    for (let at = 4064; at < 5000; at += 16) {
      sync.sync(at, true);
      if (at > 4364) audio.run(16);
    }
    expect(audio.plays).toBe(1);
    // The replay goes back: the sound is heard again, from there.
    sync.sync(2000, true);
    audio.run(16);
    expect(audio.plays).toBe(2);
    expect(audio.heard.at(-1)).toBe(2);
  });

  it('can be silenced', () => {
    const audio = fakeAudio();
    const sync = new NarrationPlayback(audio, from(0));
    sync.sync(0, true);
    sync.stop();
    expect(audio.paused).toBe(true);
    sync.stop();
    expect(audio.pauses).toBe(1);
  });
});

describe('narrationType', () => {
  const bytes = (text: string) => new TextEncoder().encode(text).buffer as ArrayBuffer;

  it('plays the stored Ogg Opus stream, and the WAV of the browser stand-in', () => {
    expect(narrationType(bytes('OggS rest of the page'))).toBe('audio/ogg; codecs=opus');
    expect(narrationType(bytes('RIFF....WAVEfmt '))).toBe('audio/wav');
    expect(narrationType(new ArrayBuffer(0))).toBe('audio/wav');
    expect(narrationType(bytes('Ogg'))).toBe('audio/wav');
  });
});
