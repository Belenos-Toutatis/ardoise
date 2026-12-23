/** Svelte actions for what opens inside a screen (a side panel, a question asked in place): where the focus goes. */
import { tick } from 'svelte';

const focused = () => (document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null);

/**
 * Gives the focus to `first`; returns what gives it back when `node` goes, unless the user put it elsewhere meanwhile: to
 * the element that had it, else to what `back` finds (the button the question had taken the place of).
 */
function borrowFocus(node: HTMLElement, first: HTMLElement | null, back?: () => HTMLElement | null | undefined) {
  const opener = focused();
  first?.focus({ preventScroll: true });
  return () => {
    const active = focused();
    if (active && !node.contains(active)) return;
    void tick().then(() => {
      if (!focused()) (opener?.isConnected ? opener : back?.())?.focus({ preventScroll: true });
    });
  };
}

/** A side panel: its `[data-panel-close]` button takes the focus, so that the keyboard goes on inside the panel. */
export function panelFocus(node: HTMLElement) {
  return { destroy: borrowFocus(node, node.querySelector<HTMLElement>('[data-panel-close]')) };
}

/**
 * A question asked in place: scrolled into view, its `[data-cancel]` (harmless) button focused so that Enter destroys
 * nothing, Escape cancels it (and only it: the panel around it stays).
 */
export function question(node: HTMLElement, options: { oncancel: () => void; back?: () => HTMLElement | null | undefined }) {
  node.scrollIntoView?.({ block: 'nearest' });
  const release = borrowFocus(node, node.querySelector<HTMLElement>('[data-cancel]'), () => options.back?.());
  const keydown = (event: KeyboardEvent) => {
    if (event.key !== 'Escape' || event.defaultPrevented) return;
    event.preventDefault();
    event.stopPropagation();
    options.oncancel();
  };
  node.addEventListener('keydown', keydown);
  return {
    destroy() {
      node.removeEventListener('keydown', keydown);
      release();
    },
  };
}
