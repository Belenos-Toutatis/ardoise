// @vitest-environment jsdom
// Where the panel of the computer's pen opens. jsdom has no layout: the boxes are given.
import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import ComputerStyle from './ComputerStyle.svelte';

let cleanup: (() => void) | null = null;

afterEach(() => {
  cleanup?.();
  cleanup = null;
  vi.restoreAllMocks();
});

/** The open panel, 330 px wide, under a button whose left edge is at `left`. */
function open(left: () => number) {
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    return (this.classList.contains('style-panel') ? { left: left(), width: 330 } : { left: left(), width: 80 }) as DOMRect;
  });
  const target = document.createElement('div');
  document.body.append(target);
  const style = { tool: 'ballpoint' as const, color: { r: 0, g: 0, b: 0, a: 255 }, width: 60 };
  const component = mount(ComputerStyle, { target, props: { style, colors: [], open: true, onchange: () => undefined } });
  cleanup = () => {
    unmount(component);
    target.remove();
  };
  flushSync();
  return target.querySelector<HTMLElement>('.style-panel')!;
}

describe('the panel of the computer\'s pen', () => {
  it('opens under its button, and moves left where it would cross the window', () => {
    let left = 100;
    window.innerWidth = 1128;
    const panel = open(() => left);
    expect(panel.style.left).toBe('0px');
    // 900 + 330 = 1230: 110 px too far to stay 8 px inside the window.
    left = 900;
    window.dispatchEvent(new Event('resize'));
    expect(panel.style.left).toBe('-110px');
  });
});
