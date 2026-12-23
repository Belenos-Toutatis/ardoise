/**
 * Browser stand-in for the microphone and narration commands (`list_microphones`,
 * `microphone_monitor*`, `narration_*`, `kept_recording*`, `delete_narration`; `set_microphone` is in `mock.ts`, with
 * the app state). Two fake microphones, a level that moves with the time, the states of the real
 * capture (waiting, receiving, silent, no data, failed), and narrations stored per note (by note
 * id, so that a rename keeps them) whose saving and deletion change the note's stamp like the
 * Rust commands do. A replay recording that cannot be saved stays pending, as in Rust, until it is
 * retried or discarded.
 *
 * M17 (docs/design/paper-projection-narration.md §3.3): a writing recording (target `writing`) is not written at the
 * stop: its sound is kept in one slot (`staged`, a key) until `save_note` takes it with the note (`takeStagedNarration`,
 * called by `mock-notes.ts`) or `narration_drop_staged` lets it go; a newer one replaces it. Its narration is in note
 * time (`base: 'note'`, speed 1, no trimming), placed from `replayStartedAtMs`, the wall clock at note time 0.
 */
import { soundInstant, soundTimeline, splitSound } from './editor/split-sound';
import { UNHANDLED, freshStamp, mockLibrary, notifyLibraryChanged, sameStamp } from './mock-data';
import type { FileStamp, Note } from './note';
import type { KeptRecording, Microphone, NarrationInfo, NarrationSaved, NarrationStatus, NarrationTarget } from './video';

/**
 * Switches for tests and for development. `silent` makes the capture deliver exact digital silence
 * (Windows blocks the microphone, or a hardware mute), `noData` that nothing arrives at all,
 * `failure` that the capture fails with that detail, `empty` that saving finds nothing recorded
 * (`emptyRecording`), `saveConflict` that saving a replay recording fails with `noteConflict`
 * (as if the note changed on disk). Delays are in milliseconds since the start.
 */
export const mockNarration = {
  microphones: [
    { id: 'mock-mic-1', name: 'Microphone Array (Realtek Audio)', isDefault: true },
    { id: 'mock-mic-2', name: 'Headset Microphone (USB Audio)', isDefault: false },
  ] as Microphone[],
  silent: false,
  noData: false,
  failure: null as string | null,
  empty: false,
  saveConflict: false,
  /** How long the capture is "waiting" before the first samples arrive. */
  receivingAfterMs: 200,
  /** How long exact silence lasts before the capture reports `silent`. */
  silentAfterMs: 1000,
  /** Pages a live recording gives narration to when it is saved. */
  livePages: 1,
  /** A stopped recording is on its way to its notes. */
  saving: false,
  /** The recordings left behind in their files. */
  kept: [] as KeptRecording[],
  /** The files shown in the Explorer. */
  shown: [] as string[],
};

/** A narration in the stand-in's store. */
interface Stored {
  info: NarrationInfo;
}

const stored = new Map<string, Stored>();

interface Capture {
  kind: 'monitoring' | 'recording';
  device: string | null;
  target: NarrationTarget | null;
  startedAt: number;
}

let capture: Capture | null = null;

/** A replay recording whose saving failed: kept until retried or discarded. */
interface Pending {
  target: Extract<NarrationTarget, { kind: 'replay' }>;
  /** The name of its note, as Rust tells it: the file name without its extension. */
  from: string;
  durationMs: number;
  startMs: number;
}

let pending: Pending | null = null;

/** The sound of a writing recording kept until the note is saved with it (one slot, as Rust's). */
interface Staged {
  key: string;
  info: NarrationInfo;
}

let staged: Staged | null = null;
let stagedCount = 0;

/** Forgets the capture and the stored narrations, and restores the switches (tests). */
export function resetMockNarration(): void {
  capture = null;
  pending = null;
  staged = null;
  stored.clear();
  mockNarration.silent = false;
  mockNarration.noData = false;
  mockNarration.failure = null;
  mockNarration.empty = false;
  mockNarration.saveConflict = false;
  mockNarration.receivingAfterMs = 200;
  mockNarration.silentAfterMs = 1000;
  mockNarration.livePages = 1;
  mockNarration.saving = false;
  mockNarration.kept = [];
  mockNarration.shown = [];
  mockNarration.microphones = [
    { id: 'mock-mic-1', name: 'Microphone Array (Realtek Audio)', isDefault: true },
    { id: 'mock-mic-2', name: 'Headset Microphone (USB Audio)', isDefault: false },
  ];
}

/** Puts a narration into the note at `path` (null removes it) without touching its stamp (tests). */
export function setMockNarration(path: string, info: NarrationInfo | null): void {
  const id = noteOf(path).note.id;
  if (info) stored.set(id, { info });
  else stored.delete(id);
}

/** The narration of the note at `path`, as the commands see it. */
export function mockNarrationOf(path: string): NarrationInfo | null {
  return stored.get(noteOf(path).note.id)?.info ?? null;
}

/** A narration shared by a split (`splitMockNarration`): what each note will hold, null for none. */
export interface MockSoundSplit {
  kept: NarrationInfo | null;
  moved: NarrationInfo | null;
}

/**
 * `split_note` with `soundOverlapMs` (`mock-export.ts`): shares the narration of the note at `path` as
 * `ardoise_media::split_narration` does (`noNarration` without one). `source` was cut at `at` ms, `extracted` is the new
 * note, beginning `origin` ms into it. Nothing is stored: `giveMockNarration` does, once the notes are.
 */
export function splitMockNarration(
  path: string,
  source: Note,
  extracted: Note,
  at: number,
  origin: number,
  overlapMs: number,
): MockSoundSplit {
  const info = mockNarrationOf(path) ?? failure('noNarration', path);
  const before = soundTimeline(source, info);
  const after = soundTimeline(extracted, info);
  const cut = soundInstant(info, at, before);
  const sounds = splitSound(info, cut, overlapMs);
  // How much earlier the new note's strokes are in its own time: that of the first one drawn.
  const drawn = after?.drawingOrder.map((i) => extracted.strokes[i].points[0].t) ?? [];
  const first = Math.min(...drawn);
  const shift = !before || !after ? origin : drawn.length > 0 ? before.toReplay(first + origin) - after.toReplay(first) : cut;
  return {
    kept: sounds.kept > 0 ? { ...info, durationMs: Math.round(sounds.kept) } : null,
    moved:
      sounds.moved > 0
        ? { ...info, durationMs: Math.round(sounds.moved), startMs: Math.round(Math.max(info.startMs, cut - overlapMs) - shift) }
        : null,
  };
}

/** Gives the note of this id a narration (null: none), its file written at the same time. */
export function giveMockNarration(id: string, info: NarrationInfo | null): void {
  if (info) stored.set(id, { info });
  else stored.delete(id);
}

/** The key of the writing recording kept in memory, or null (tests). */
export function mockStagedNarration(): { key: string; info: NarrationInfo } | null {
  return staged ? { key: staged.key, info: { ...staged.info } } : null;
}

/**
 * `save_note` with a narration key (`mock-notes.ts`): the sound kept under `key`, or `noStagedNarration` (nothing is
 * written then). The slot stays until `commitStagedNarration`: a save that fails afterwards (a conflict) leaves it.
 */
export function stagedNarrationFor(key: string): NarrationInfo {
  if (!staged || staged.key !== key) failure('noStagedNarration', key);
  return { ...staged.info };
}

/** The note at `path` was saved with the sound kept under `key`: it is that note's narration now, the slot is empty. */
export function commitStagedNarration(path: string, key: string): void {
  const info = stagedNarrationFor(key);
  stored.set(noteOf(path).note.id, { info });
  staged = null;
}

function failure(code: string, message: string): never {
  throw { code, message };
}

function noteOf(path: string) {
  return mockLibrary().notes.get(path) ?? failure('noteNotFound', path);
}

function microphoneNamed(device: string | null): Microphone {
  const list = mockNarration.microphones;
  if (list.length === 0) return failure('noMicrophone', 'no microphone');
  if (device === null) return list.find((m) => m.isDefault) ?? list[0];
  return list.find((m) => m.id === device) ?? failure('microphoneNotFound', device);
}

function begin(kind: Capture['kind'], device: string | null, target: NarrationTarget | null): void {
  microphoneNamed(device);
  if (capture) failure('narrationBusy', 'a capture is already running');
  capture = { kind, device, target, startedAt: Date.now() };
}

/** Status of the capture under way: a level that moves with the time, or the switch's state. */
function status(): NarrationStatus {
  const kept = { pending: pending !== null, ...(pending ? { pendingFrom: pending.from } : {}) };
  if (!capture) {
    return {
      state: 'idle',
      capture: null,
      level: { peak: 0, rms: 0 },
      elapsedMs: 0,
      device: null,
      failure: null,
      ...kept,
      saving: mockNarration.saving,
    };
  }
  const elapsedMs = Math.max(0, Date.now() - capture.startedAt);
  const device = microphoneNamed(capture.device).name;
  const base = { state: capture.kind, elapsedMs, device, ...kept, saving: mockNarration.saving };
  const none = { peak: 0, rms: 0 };
  if (mockNarration.failure !== null) {
    return { ...base, capture: 'failed', level: none, failure: mockNarration.failure };
  }
  if (mockNarration.noData) return { ...base, capture: 'noData', level: none, failure: null };
  if (elapsedMs < mockNarration.receivingAfterMs) return { ...base, capture: 'waiting', level: none, failure: null };
  if (mockNarration.silent) {
    return {
      ...base,
      capture: elapsedMs >= mockNarration.silentAfterMs ? 'silent' : 'waiting',
      level: none,
      failure: null,
    };
  }
  const rms = 0.12 + 0.1 * Math.sin(elapsedMs / 170) ** 2;
  const peak = Math.min(1, rms * (2 + Math.abs(Math.sin(elapsedMs / 53))));
  return { ...base, capture: 'receiving', level: { peak, rms }, failure: null };
}

/** A silent 16-bit mono WAV file of `durationMs` (at most two seconds are written). */
export function silentWav(durationMs: number, sampleRate = 8000): ArrayBuffer {
  const samples = Math.round((Math.min(Math.max(durationMs, 0), 2000) / 1000) * sampleRate);
  const buffer = new ArrayBuffer(44 + samples * 2);
  const view = new DataView(buffer);
  const text = (offset: number, value: string) => {
    for (let i = 0; i < value.length; i++) view.setUint8(offset + i, value.charCodeAt(i));
  };
  text(0, 'RIFF');
  view.setUint32(4, 36 + samples * 2, true);
  text(8, 'WAVE');
  text(12, 'fmt ');
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); // PCM
  view.setUint16(22, 1, true); // mono
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  text(36, 'data');
  view.setUint32(40, samples * 2, true);
  return buffer;
}

function newStamp(path: string): FileStamp {
  const entry = noteOf(path);
  entry.stamp = freshStamp(entry.stamp.len + 1);
  notifyLibraryChanged();
  return { modified: { ...entry.stamp.modified }, len: entry.stamp.len };
}

function checkStamp(path: string, stamp: FileStamp | null): void {
  const entry = noteOf(path);
  if (!stamp || !sameStamp(entry.stamp, stamp)) failure('noteConflict', path);
}

/** Writes a replay recording into the note at `path`, like `Library::save` with the stamp. */
function saveReplay(
  target: Extract<NarrationTarget, { kind: 'replay' }>,
  path: string,
  stamp: FileStamp | null,
  durationMs: number,
  startMs: number,
): NarrationSaved {
  if (mockNarration.saveConflict) failure('noteConflict', path);
  checkStamp(path, stamp);
  const id = noteOf(path).note.id;
  stored.set(id, {
    info: { durationMs, base: 'replay', speed: target.speed, maxPauseMs: target.maxPauseMs, startMs },
  });
  return { stamp: newStamp(path), durationMs, pages: 0 };
}

export function mockNarrationInvoke(command: string, args: Record<string, unknown>): unknown {
  switch (command) {
    case 'list_microphones':
      return mockNarration.microphones.map((m) => ({ ...m }));
    case 'microphone_monitor':
      begin('monitoring', (args.device as string | null) ?? null, null);
      return undefined;
    case 'microphone_monitor_stop':
      // Only a level-only capture: a recording is never touched.
      if (capture?.kind === 'monitoring') capture = null;
      return undefined;
    case 'narration_start': {
      const target = args.target as NarrationTarget;
      if (target.kind === 'replay' || target.kind === 'writing') noteOf(target.path);
      if (pending) failure('narrationBusy', 'a recording is waiting to be saved or discarded');
      // A monitor gives way to the recording.
      if (capture?.kind === 'monitoring') capture = null;
      begin('recording', (args.device as string | null) ?? null, target);
      return undefined;
    }
    case 'narration_status':
      return status();
    case 'narration_stop': {
      const current = capture;
      capture = null;
      if (!current || current.kind === 'monitoring') {
        if (args.save && !current) failure('noRecording', 'no recording is running');
        return null;
      }
      if (!args.save) return null;
      if (mockNarration.empty) failure('emptyRecording', 'nothing was recorded');
      const durationMs = Math.max(0, Date.now() - current.startedAt);
      const target = current.target;
      if (target?.kind === 'writing') {
        // Exact silence all along: Windows kept the microphone from the app; nothing is kept (the strokes stay).
        if (mockNarration.silent) failure('microphoneSilent', 'the microphone gave only silence');
        // In note time: the first sample comes this long after note time 0.
        const at = args.replayStartedAtMs as number | null | undefined;
        const startMs = typeof at === 'number' ? Math.round(current.startedAt - at) : 0;
        // A newer sound replaces the one kept (and, in Rust, its backup copy).
        stagedCount += 1;
        staged = {
          key: `staged-${stagedCount}`,
          info: { durationMs, base: 'note', speed: 1, maxPauseMs: null, startMs },
        };
        return { stamp: null, durationMs, pages: 1, staged: staged.key } satisfies NarrationSaved;
      }
      if (target?.kind === 'replay') {
        // The replay instant of the first sample: the recording started this long after the
        // replay was at instant 0 (negative when it started before).
        const at = args.replayStartedAtMs as number | null | undefined;
        const startMs = typeof at === 'number' ? Math.round(current.startedAt - at) : target.startMs;
        const path = (args.path as string | null) ?? target.path;
        try {
          return saveReplay(target, path, (args.stamp as FileStamp | null) ?? null, durationMs, startMs);
        } catch (error) {
          // Kept, not lost: the user retries or discards.
          pending = { target, from: path.replace(/^.*[\\/]/, '').replace(/\.[^.]*$/, ''), durationMs, startMs };
          throw error;
        }
      }
      return { stamp: null, durationMs, pages: mockNarration.livePages } satisfies NarrationSaved;
    }
    case 'narration_retry': {
      if (!pending) failure('noPendingNarration', 'no recording is waiting');
      const saved = saveReplay(
        pending.target,
        args.path as string,
        (args.stamp as FileStamp | null) ?? null,
        pending.durationMs,
        pending.startMs,
      );
      pending = null;
      return saved;
    }
    case 'narration_discard':
      if (!pending) failure('noPendingNarration', 'no recording is waiting');
      pending = null;
      return undefined;
    case 'narration_drop_staged':
      // Only the sound kept under this key: another (newer) one stays.
      if (staged?.key === args.key) staged = null;
      return undefined;
    case 'kept_recordings':
      return mockNarration.kept.map((kept) => ({ ...kept }));
    case 'kept_recording_settle':
      mockNarration.kept = mockNarration.kept.filter((kept) => kept.file !== args.file);
      return undefined;
    case 'kept_recording_show':
      if (!mockNarration.kept.some((kept) => kept.file === args.file)) failure('keptRecordingFailed', args.file as string);
      mockNarration.shown.push(args.file as string);
      return undefined;
    case 'narration_info':
      return mockNarrationOf(args.path as string);
    case 'narration_audio': {
      const info = mockNarrationOf(args.path as string);
      if (!info) failure('noNarration', args.path as string);
      return silentWav(info.durationMs);
    }
    case 'delete_narration': {
      const path = args.path as string;
      checkStamp(path, args.stamp as FileStamp);
      if (!stored.has(noteOf(path).note.id)) failure('noNarration', path);
      stored.delete(noteOf(path).note.id);
      return newStamp(path);
    }
    default:
      return UNHANDLED;
  }
}
