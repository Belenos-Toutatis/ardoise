// @vitest-environment jsdom
// What the global stylesheet promises on every screen. jsdom applies the cascade but neither `var()` nor `:hover`.
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { beforeAll, describe, expect, it } from 'vitest';

beforeAll(() => {
  const style = document.createElement('style');
  style.textContent = readFileSync(resolve(process.cwd(), 'ui/src/app.css'), 'utf8');
  document.head.append(style);
});

/** Contrast of two `#rrggbb` colours (WCAG 2). */
function contrast(a: string, b: string): number {
  const luminance = (hex: string) =>
    [1, 3, 5]
      .map((i) => parseInt(hex.slice(i, i + 2), 16) / 255)
      .map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
      .reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
  const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

describe('app.css', () => {
  it('shows a disabled button as one, on every screen', () => {
    document.body.innerHTML = ['', ' primary', ' ghost', ' danger']
      .map((kind) => `<button class="button${kind}" disabled>x</button>`)
      .join('');
    for (const button of document.querySelectorAll('button')) {
      const style = getComputedStyle(button);
      expect([button.className, style.opacity, style.cursor]).toEqual([button.className, '0.5', 'default']);
    }
  });

  it('does not highlight a disabled button under the pointer', () => {
    const rules = [...document.styleSheets[0].cssRules] as CSSStyleRule[];
    const hovers = rules.map((rule) => rule.selectorText).filter((selector) => /\.button\b[^,]*:hover/.test(selector ?? ''));
    expect(hovers.length).toBeGreaterThan(0);
    for (const selector of hovers) expect(selector).toContain(':not(:disabled)');
  });

  it('gives the end of a binder row to its tools while its menu is open, not while its sub-binders show', () => {
    const row = (expanded: boolean, menuOpen: boolean) => {
      document.body.innerHTML = `<div class="nav-row">
        <button class="twisty" aria-expanded="${expanded}"></button>
        <button class="nav-item"></button>
        <span class="binder-menu"><button aria-haspopup="menu" aria-expanded="${menuOpen}"></button></span>
        <button class="add-sub"></button>
      </div>`;
      const style = (selector: string) => getComputedStyle(document.querySelector(selector)!);
      return { room: style('.nav-item').paddingRight, clicks: style('.add-sub').pointerEvents };
    };
    const closed = row(false, false);
    expect(row(false, true)).not.toEqual(closed);
    expect(row(true, true)).toEqual(row(false, true));
    expect(row(true, false)).toEqual(closed);
  });

  it.each(['light', 'dark'])('keeps the text of the filled destructive button readable (%s theme)', (theme) => {
    document.documentElement.dataset.theme = theme;
    document.body.innerHTML = '<button class="button primary danger-fill">x</button>';
    const style = getComputedStyle(document.querySelector('button')!);
    const value = (colour: string) => {
      const name = /^var\((--[\w-]+)\)$/.exec(colour)?.[1];
      return name ? style.getPropertyValue(name).trim() : colour.replace(/^rgb\(255, 255, 255\)$/, '#ffffff');
    };
    expect(contrast(value(style.color), style.getPropertyValue('--danger').trim())).toBeGreaterThanOrEqual(4.5);
  });
});
