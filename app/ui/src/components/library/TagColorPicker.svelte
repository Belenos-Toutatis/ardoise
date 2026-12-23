<script lang="ts">
  /**
   * The colour of one tag (milestone M10): a small button showing it, which opens the palette
   * (each colour, or none) as a menu: the arrow keys move between the colours, Enter or Space
   * chooses one, Escape or a click elsewhere closes it. The colour belongs to the library
   * (`_ardoise/tags.json`), so it changes on every note carrying the tag at once.
   */
  import { tick } from 'svelte';
  import { t } from '../../lib/i18n.svelte';
  import { TAG_COLORS, type TagColor } from '../../lib/tag-colors';
  import type { TagColorState } from '../../lib/tag-colors.svelte';

  /** Pixels kept between the palette and the edge of what cuts it off. */
  const MARGIN = 8;

  let { tag, colors }: { tag: string; colors: TagColorState } = $props();

  let open = $state(false);
  let root = $state<HTMLElement | null>(null);
  let trigger = $state<HTMLButtonElement | null>(null);
  let palette = $state<HTMLElement | null>(null);

  const current = $derived(colors.of(tag));
  const label = $derived(
    t('library.tagColor.button', { tag, color: current ? t(`library.tagColor.names.${current}`) : t('library.tagColor.none') }),
  );

  async function toggle() {
    open = !open;
    if (open) {
      await tick();
      fit();
      root?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
    }
  }

  /**
   * The palette opens to the left of its button: shifts it so that the window and what scrolls around it (the tags dialog,
   * the sidebar) do not cut it off.
   */
  function fit() {
    if (!palette) return;
    const { left, right } = palette.getBoundingClientRect();
    let [from, to] = [0, window.innerWidth];
    for (let box = root?.parentElement; box; box = box.parentElement) {
      if (!['auto', 'scroll', 'hidden', 'clip'].includes(getComputedStyle(box).overflowX)) continue;
      const edges = box.getBoundingClientRect();
      [from, to] = [Math.max(from, edges.left), Math.min(to, edges.right)];
    }
    const shift = Math.max(from + MARGIN - left, Math.min(0, to - MARGIN - right));
    palette.style.setProperty('--shift', `${Math.round(shift)}px`);
  }

  /**
   * Opens the palette (the tag's context menu, « Couleur… »); nothing when it is open already. A moment later: the click
   * that chose the menu entry is still on its way to the window, whose handler would close the palette just opened.
   */
  export function show(): void {
    setTimeout(() => {
      if (!open) void toggle();
    }, 0);
  }

  /** Arrow keys, Home and End move the focus between the colours (it wraps around). */
  function move(event: KeyboardEvent) {
    const steps: Record<string, number> = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 };
    if (!(event.key in steps) && event.key !== 'Home' && event.key !== 'End') return;
    event.preventDefault();
    const items = [...(root?.querySelectorAll<HTMLElement>('[role="menuitemradio"]') ?? [])];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? items.length - 1 : at + steps[event.key];
    items[(next + items.length) % items.length]?.focus();
  }

  async function choose(color: TagColor | null) {
    open = false;
    trigger?.focus();
    if (color !== current) await colors.set(tag, color);
  }

  function onkeydown(event: KeyboardEvent) {
    if (open && event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      open = false;
      trigger?.focus();
    }
  }

  function outside(event: MouseEvent) {
    if (open && root && !root.contains(event.target as Node)) open = false;
  }
</script>

<svelte:window onclick={outside} />

<!-- The keydown handler only handles Escape bubbling up from the buttons inside. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<span class="tag-color-picker" bind:this={root} {onkeydown}>
  <button
    bind:this={trigger}
    type="button"
    class="icon-button tag-color-trigger"
    class:has-color={current !== null}
    data-tag-color={current}
    aria-label={label}
    title={label}
    aria-haspopup="menu"
    aria-expanded={open}
    onclick={toggle}
  >
    <span class="tag-dot" aria-hidden="true"></span>
  </button>
  {#if open}
    <span
      class="tag-color-palette"
      bind:this={palette}
      role="menu"
      aria-label={t('library.tagColor.palette', { tag })}
      tabindex="-1"
      onkeydown={move}
    >
      {#each TAG_COLORS as color (color)}
        <button
          type="button"
          role="menuitemradio"
          tabindex={current === color ? 0 : -1}
          class="swatch"
          data-tag-color={color}
          aria-checked={current === color}
          aria-label={t(`library.tagColor.names.${color}`)}
          title={t(`library.tagColor.names.${color}`)}
          onclick={() => choose(color)}
        >
          <span class="tag-dot" aria-hidden="true"></span>
        </button>
      {/each}
      <button
        type="button"
        role="menuitemradio"
        tabindex={current === null ? 0 : -1}
        class="swatch none"
        aria-checked={current === null}
        aria-label={t('library.tagColor.none')}
        title={t('library.tagColor.none')}
        onclick={() => choose(null)}
      >
        <span aria-hidden="true">∅</span>
      </button>
    </span>
  {/if}
</span>

<style>
  .tag-color-picker {
    position: relative;
    display: inline-flex;
    flex: none;
  }

  .tag-color-trigger {
    width: 1.5rem;
    height: 1.5rem;
  }

  .tag-color-trigger:not(.has-color) .tag-dot {
    background: transparent;
  }

  .tag-color-palette {
    position: absolute;
    top: 100%;
    /* `fit()` sets --shift. */
    right: calc(-1 * var(--shift, 0px));
    z-index: 20;
    display: grid;
    grid-template-columns: repeat(5, 1.9rem);
    gap: 0.3rem;
    padding: 0.45rem;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .swatch {
    display: grid;
    place-items: center;
    width: 1.9rem;
    height: 1.9rem;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--surface);
    color: var(--muted);
    cursor: pointer;
  }

  .swatch .tag-dot {
    width: 1rem;
    height: 1rem;
  }

  .swatch[aria-checked='true'] {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
