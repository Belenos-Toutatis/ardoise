// @vitest-environment jsdom
// The modal dialog's focus on opening.
import { createRawSnippet, flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import Modal from './Modal.svelte';

let cleanup: (() => void) | null = null;

afterEach(() => {
  cleanup?.();
  cleanup = null;
  vi.restoreAllMocks();
});

describe('Modal', () => {
  it('gives the focus to the button asked for without scrolling the dialog to it', () => {
    const focus = vi.spyOn(HTMLElement.prototype, 'focus');
    const target = document.createElement('div');
    document.body.append(target);
    const children = createRawSnippet(() => ({
      render: () => '<div><p>Content</p><button data-autofocus>Export</button></div>',
    }));
    const component = mount(Modal, { target, props: { title: 'Dialog', onclose: () => undefined, children } });
    cleanup = () => {
      unmount(component);
      target.remove();
    };
    flushSync();
    const button = target.querySelector<HTMLElement>('[data-autofocus]')!;
    expect(document.activeElement).toBe(button);
    // A tall dialog must open on its title, not scrolled down to the button.
    const options = focus.mock.calls.filter((_, i) => focus.mock.contexts[i] === button).map(([init]) => init);
    expect(options).toEqual([{ preventScroll: true }]);
  });
});

/** A modal around `html`; returns it with the helpers of the tests of Tab. */
function open(html: string) {
  const target = document.createElement('div');
  document.body.append(target);
  const children = createRawSnippet(() => ({ render: () => `<div>${html}</div>` }));
  const component = mount(Modal, { target, props: { title: 'Dialog', onclose: () => undefined, children } });
  cleanup = () => {
    unmount(component);
    target.remove();
  };
  flushSync();
  const q = (selector: string) => target.querySelector<HTMLElement>(selector)!;
  /** Tab pressed on `from`: true when the dialog moved the focus itself (else the browser goes on inside the dialog). */
  const tab = (from: HTMLElement, shiftKey = false) => {
    from.focus();
    expect(document.activeElement).toBe(from);
    const event = new KeyboardEvent('keydown', { key: 'Tab', shiftKey, bubbles: true, cancelable: true });
    from.dispatchEvent(event);
    return event.defaultPrevented;
  };
  return { q, tab };
}

const RADIOS =
  '<fieldset><label><input type="radio" name="format" id="png">PNG</label>' +
  '<label><input type="radio" name="format" id="pdf" checked>PDF</label></fieldset>';
const PREVIEW = '<details><summary id="summary">Preview</summary><pre tabindex="0" id="text">Text</pre></details>';

describe('Modal: Tab stays inside', () => {
  it('takes the checked radio of a group for its stop, not the first one', () => {
    const { q, tab } = open(`${RADIOS}<button id="cancel">Cancel</button><button id="run">Run</button>`);
    expect(tab(q('#pdf'), true)).toBe(true);
    expect(document.activeElement).toBe(q('#run'));
    expect(tab(q('#run'))).toBe(true);
    expect(document.activeElement).toBe(q('#pdf'));
  });

  it('reaches a summary, and leaves out what a closed details hides', () => {
    const { q, tab } = open(`<button id="first">Run</button>${PREVIEW}`);
    // From the button the browser goes on to the summary by itself.
    expect(tab(q('#first'))).toBe(false);
    expect(tab(q('#summary'))).toBe(true);
    expect(document.activeElement).toBe(q('#first'));
    expect(tab(q('#first'), true)).toBe(true);
    expect(document.activeElement).toBe(q('#summary'));
    // Opened, its text is the last stop.
    q('details').setAttribute('open', '');
    expect(tab(q('#summary'))).toBe(false);
    expect(tab(q('#text'))).toBe(true);
    expect(document.activeElement).toBe(q('#first'));
  });

  it('leaves out the controls of a disabled fieldset and what is not shown', () => {
    const { q, tab } = open(
      '<fieldset disabled><input id="off"></fieldset><button id="first">A</button><button id="last">B</button>' +
        '<button hidden>C</button><div style="display: none"><button>D</button></div>' +
        '<button style="visibility: hidden">E</button><button tabindex="-1">F</button>',
    );
    expect(tab(q('#first'), true)).toBe(true);
    expect(document.activeElement).toBe(q('#last'));
    expect(tab(q('#last'))).toBe(true);
    expect(document.activeElement).toBe(q('#first'));
  });

  it('takes the focus back when the fieldset of the focused control is disabled', async () => {
    vi.spyOn(document, 'hasFocus').mockReturnValue(true);
    const { q } = open('<fieldset><input id="name"></fieldset><button>Cancel</button>');
    q('#name').focus();
    q('fieldset').setAttribute('disabled', '');
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(document.activeElement).toBe(q('.modal'));
  });
});
