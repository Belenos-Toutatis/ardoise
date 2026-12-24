/**
 * Plays a note's narration along with its replay. The narration is in the replay time of the
 * options it was recorded with (docs/design/media.md), so while the replay uses those options the
 * sound at replay instant `r` is at `(r - startMs) / 1000` seconds into the audio: it starts when
 * the replay reaches `startMs` (at once when that is negative: the sound began before the
 * drawing), and stops at its end.
 *
 * That end is the note's own (`durationMs`), not the element's `duration`: the WebView counts in
 * it the samples an Ogg Opus stream says to skip, 0.4 s of them in a sound cut with its note.
 * Between the two the element has ended, and `play()` on an ended element starts it over.
 *
 * The WebView also ends the element at once when it is put somewhere in the last page of the stream (up to a second of
 * sound), as a sound that starts late is near the end. So an element that has ended stays so until the replay goes back.
 */

/**
 * The media type of a narration's bytes (`narration_audio`): the note's own Ogg Opus stream,
 * which the WebView plays and seeks itself (M10: no longer decoded to a WAV file), or a WAV file
 * (the browser stand-in).
 */
export function narrationType(bytes: ArrayBuffer): string {
  const head = new Uint8Array(bytes, 0, Math.min(4, bytes.byteLength));
  return String.fromCharCode(...head) === 'OggS' ? 'audio/ogg; codecs=opus' : 'audio/wav';
}

/** How far the sound may drift from the replay before it is put back in place, seconds. */
const DRIFT_S = 0.25;

/** Small differences of position are not worth a seek, seconds. */
const SEEK_EPSILON_S = 0.05;

/** The part of `HTMLAudioElement` used, so that tests can stand in for it. */
export type AudioLike = Pick<HTMLAudioElement, 'currentTime' | 'duration' | 'ended' | 'paused' | 'play' | 'pause'>;

export class NarrationPlayback {
  readonly #audio: AudioLike;
  readonly #startMs: number;
  /** Length of the sound, seconds. */
  readonly #lengthS: number;
  /** Where the replay last had the sound playing, seconds into it. */
  #lastS = Infinity;

  constructor(audio: AudioLike, narration: { startMs: number; durationMs: number }) {
    this.#audio = audio;
    this.#startMs = narration.startMs;
    this.#lengthS = narration.durationMs / 1000;
  }

  /** Puts the sound where the replay is (`positionMs`), playing or not. Call at every frame. */
  sync(positionMs: number, playing: boolean): void {
    const audio = this.#audio;
    const wanted = (positionMs - this.#startMs) / 1000;
    const length = Number.isFinite(audio.duration) ? Math.min(audio.duration, this.#lengthS) : this.#lengthS;
    if (!playing || wanted < 0 || wanted >= length) {
      if (!audio.paused) audio.pause();
      // Ready to start from the right place.
      const place = Math.min(Math.max(wanted, 0), length);
      if (Math.abs(audio.currentTime - place) > SEEK_EPSILON_S) audio.currentTime = place;
      return;
    }
    // Nothing is left to hear from there on.
    if (audio.ended && wanted >= this.#lastS) return;
    this.#lastS = wanted;
    if (Math.abs(audio.currentTime - wanted) > (audio.paused ? SEEK_EPSILON_S : DRIFT_S)) {
      audio.currentTime = wanted;
    }
    // An element that has just ended there is left alone: it would start over.
    if (audio.paused && !audio.ended) {
      // The browser may refuse to start sound without a gesture: the replay then goes on silently.
      void Promise.resolve(audio.play()).catch(() => {});
    }
  }

  /** Silences the sound (the narration is switched off, the replay is left). */
  stop(): void {
    if (!this.#audio.paused) this.#audio.pause();
  }
}
