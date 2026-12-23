// « Clear the page » from the buttons and the keyboard: « Undo the clearing » is offered only when it can give
// something back. Rust takes the finished strokes of the visible layers, drops those in progress, and leaves the rest.
import { describe, expect, it, vi } from 'vitest';
import type { LiveBatch, LiveEvent, LiveSnapshot, LiveStroke } from './live';
import { sendCommand } from './live-actions';
import { DEFAULT_VIEW, LiveState } from './live-state.svelte';
import type { Stroke } from './note';

const BLACK = { r: 0, g: 0, b: 0, a: 255 };

function stroke(layer: number): Stroke {
  return { tool: 'ballpoint', color: BLACK, width: 60, layer, points: [{ x: 700, y: 700, pressure: 0.6, t: 0 }] };
}

function snapshot(strokes: Stroke[]): LiveSnapshot {
  return {
    state: 'live',
    page: {
      id: 'p1',
      title: '',
      created: 1_792_000_000_000,
      modified: 1_792_000_000_000,
      page: { width: 29700, height: 21600 },
      background: { paper: 'white', template: 'blank', texture: false },
      tags: [],
      layers: [
        { name: 'Calque 1', visible: true },
        { name: 'Correction', visible: false },
      ],
      strokes,
      timing: 'recorded',
      origin: { kind: 'live' },
    },
    pageIndex: 0,
    pageCount: 1,
    orientation: 'landscape',
    layer: 0,
    style: { tool: 'ballpoint', color: BLACK, width: 60 },
    view: { ...DEFAULT_VIEW },
    hover: null,
    presentation: null,
    saved: [],
  };
}

/** Whether the window is offered to undo the clearing of a page with `strokes`, `events` received since. */
async function offered(strokes: Stroke[], ...events: LiveEvent[]): Promise<boolean> {
  const live = new LiveState();
  live.initial(snapshot(strokes));
  live.receive({ events, sentAt: 0 } satisfies LiveBatch);
  const liveCommand = vi.fn(async () => {});
  const onCleared = vi.fn();
  sendCommand(
    { live, commands: { liveCommand, liveSetView: vi.fn(async () => {}) }, aspect: () => 1, onerror: vi.fn(), onCleared },
    'clearPage',
  );
  expect(liveCommand).toHaveBeenCalledWith({ kind: 'clearPage' });
  await Promise.resolve();
  await Promise.resolve();
  return onCleared.mock.calls.length > 0;
}

describe('undo the clearing', () => {
  it('is offered when a finished stroke of a visible layer goes', async () => {
    expect(await offered([stroke(0)])).toBe(true);
    expect(await offered([stroke(1), stroke(0)])).toBe(true);
  });

  it('is not offered on an empty page, nor when the only ink is on a hidden layer: it stays', async () => {
    expect(await offered([])).toBe(false);
    expect(await offered([stroke(1)])).toBe(false);
  });

  it('is not offered for a stroke in progress alone, which does not come back', async () => {
    const progress: LiveStroke = {
      tool: 'ballpoint',
      color: BLACK,
      width: 60,
      layer: 0,
      points: [{ x: 700, y: 700, p: 0.6, t: 0, recv: 0 }],
    };
    expect(await offered([], { type: 'strokeStart', pageIndex: 0, stroke: progress })).toBe(false);
    const computer: LiveEvent = { type: 'strokeStart', pageIndex: 0, pen: 'computer', id: 1, stroke: progress };
    expect(await offered([], computer)).toBe(false);
    expect(await offered([stroke(0)], computer)).toBe(true);
  });
});
