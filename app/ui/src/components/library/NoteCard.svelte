<script lang="ts">
  /** One note of the grid: thumbnail, title, date, binder, favourite star, tags, selection and menu. */
  import { tick, untrack } from 'svelte';
  import { startDragOut, type DragOutPhase } from '../../lib/drag-out';
  import { currentLocale, t } from '../../lib/i18n.svelte';
  import { displayTitle, formatDate, type MoveStep } from '../../lib/library-logic';
  import type { LibraryState } from '../../lib/library-state.svelte';
  import { pointOf, type Point } from '../../lib/context-menu';
  import { whenNearViewport } from '../../lib/near-viewport';
  import type { NoteSummary } from '../../lib/note';
  import { noteDrawn } from '../../lib/perf';
  import { resumeBlock } from '../../lib/live-resume.svelte';
  import { tablet } from '../../lib/tablet-state.svelte';
  import { cardMenu, type CardMenu } from './card-menu';
  import Menu from './Menu.svelte';

  let {
    note,
    lib,
    index,
    active,
    onopen,
    onnavigate,
    onfocuscard,
    onrenamed,
    onresume,
    onmoved,
  }: {
    note: NoteSummary;
    lib: LibraryState;
    index: number;
    /** The card that takes the Tab stop of the grid. */
    active: boolean;
    onopen: (note: NoteSummary) => void;
    onnavigate: (event: KeyboardEvent, index: number) => void;
    onfocuscard: (index: number) => void;
    onrenamed: (path: string) => void;
    /** « Reprendre en mode direct » (M12): live mode takes the window, on this note. */
    onresume?: (note: NoteSummary) => void;
    /** The card was moved by the keyboard (Alt + arrows): the grid gives the focus back to it. */
    onmoved?: (path: string) => void;
  } = $props();

  /** Alt + these keys move the card in the free order of a binder. */
  const MOVES: Record<string, MoveStep> = { ArrowLeft: 'earlier', ArrowRight: 'later', Home: 'start', End: 'end' };

  let src = $state<string | null>(null);
  let host = $state<HTMLElement | null>(null);
  let item = $state<HTMLElement | null>(null);
  let renaming = $state(false);
  let draft = $state('');
  let input = $state<HTMLInputElement | null>(null);
  let dragOut = $state<DragOutPhase>('idle');
  let menu = $state<{ show: (at?: Point) => void } | null>(null);
  /** What the menu offers, built when it opens: with a thousand cards, not one menu is kept up to date for nothing. */
  let menuContent = $state<CardMenu | null>(null);

  const locale = $derived(currentLocale());
  const title = $derived(displayTitle(note, locale));
  const selected = $derived(lib.isSelected(note.path));
  const dragCount = $derived(lib.dragOutCount(note.path));
  const dragLabel = $derived(
    dragCount > 1 ? t('library.drag.handleMany', { count: dragCount }) : t('library.drag.handle'),
  );
  /** Why the note cannot be resumed in live mode now (a tablet is needed). */
  function resumeHint(): string | null {
    const block = resumeBlock(tablet.status);
    return block === 'noTablet' ? t('live.resume.noTablet') : block === 'busy' ? t('live.resume.tabletBusy') : null;
  }

  /** Builds the menu for what the library holds now: the whole selection if this card is part of it, else this note. */
  function buildMenu() {
    menuContent = cardMenu(lib, note, { title, rename: startRename, resume: onresume, resumeHint: onresume ? resumeHint() : null });
  }
  /** The mark of the place a dragged card would land at, on the side of this card it is on. */
  const insertion = $derived(lib.insertion?.path === note.path ? lib.insertion.side : null);
  const stampKey = $derived(
    `${note.stamp.modified.secs_since_epoch}.${note.stamp.modified.nanos_since_epoch}.${note.stamp.len}`,
  );

  // The thumbnail is fetched when the card scrolls near the viewport (at once without IntersectionObserver).
  $effect(() => {
    const path = note.path;
    void stampKey;
    if (!host) return;
    let cancelled = false;
    const stop = whenNearViewport(host, () => {
      void lib.thumbnail(path, untrack(() => note.stamp)).then((url) => {
        if (!cancelled) src = url;
      });
    });
    return () => {
      cancelled = true;
      stop();
    };
  });

  $effect(() => {
    if (renaming) {
      input?.focus();
      input?.select();
    }
  });

  /** Click or Enter: Shift selects a range, Ctrl toggles, otherwise the note opens. */
  function activate(event: MouseEvent | KeyboardEvent) {
    if (event.shiftKey) lib.selectRange(note.path);
    else if (event.ctrlKey || event.metaKey) lib.toggle(note.path);
    else onopen(note);
  }

  /** The card's box: ticks or unticks the note; with Shift, selects the range up to it, as a Shift-click on the card. */
  function check(event: MouseEvent) {
    // The state decides what the box shows, not the click.
    event.preventDefault();
    if (event.shiftKey) lib.selectRange(note.path);
    else lib.toggle(note.path);
  }

  /**
   * The keys of the card's box, which keeps the focus once ticked with the mouse: Delete puts the ticked notes in the trash
   * (never this one alone when it is not ticked), F2 renames this note. Ctrl+A and Escape are `Home`'s.
   */
  function boxKeydown(event: KeyboardEvent) {
    if (event.key === 'Delete') {
      event.preventDefault();
      if (!event.repeat && lib.selected.length > 0) void lib.trashNotes([...lib.selected]);
    } else if (event.key === 'F2') {
      event.preventDefault();
      startRename();
    }
  }

  function keydown(event: KeyboardEvent) {
    const key = event.key;
    if (key === 'Enter') {
      event.preventDefault();
      activate(event);
    } else if (key === ' ') {
      event.preventDefault();
      if (event.shiftKey) lib.selectRange(note.path);
      else lib.toggle(note.path);
    } else if ((event.ctrlKey || event.metaKey) && key.toLowerCase() === 'a') {
      event.preventDefault();
      lib.selectAll();
    } else if (key === 'Escape') {
      // A selection takes the key: the side panel, if one is open, closes at the next press.
      if (lib.selected.length > 0) event.preventDefault();
      lib.clearSelection();
    } else if (key === 'Delete') {
      event.preventDefault();
      // Held down, the key would go on to the cards that take the place of this one.
      if (!event.repeat) void lib.trashNotes(lib.isSelected(note.path) ? [...lib.selected] : [note.path]);
    } else if (key === 'F2') {
      event.preventDefault();
      startRename();
    } else if (event.altKey && !event.ctrlKey && !event.metaKey && lib.canReorder && key in MOVES) {
      // The keyboard's way to reorder the free order of a binder (the drag's alternative).
      event.preventDefault();
      void lib.moveCards(note.path, MOVES[key], event.repeat).then((moved) => moved && onmoved?.(note.path));
    } else if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'].includes(key)) {
      onnavigate(event, index);
    }
  }

  // Space activates a button on key release: keep it from opening the note.
  function keyup(event: KeyboardEvent) {
    if (event.key === ' ') event.preventDefault();
  }

  function dragstart(event: DragEvent) {
    const paths = lib.beginDrag(note.path);
    if (event.dataTransfer) {
      event.dataTransfer.effectAllowed = 'move';
      event.dataTransfer.setData('application/x-ardoise-notes', JSON.stringify(paths));
      event.dataTransfer.setData('text/plain', paths.join('\n'));
    }
  }

  /** A drag over the card, in the free order of a binder: the mark shows on which side of it the cards would land. */
  function dragover(event: DragEvent) {
    if (!lib.canReorder || !lib.dragging) return;
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const side = event.clientX < box.left + box.width / 2 ? 'before' : 'after';
    if (!lib.hoverSpot(note.path, side)) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'move';
  }

  function dragleave(event: DragEvent) {
    if (!(event.currentTarget as HTMLElement).contains(event.relatedTarget as Node | null)) lib.leaveSpot(note.path);
  }

  function drop(event: DragEvent) {
    if (!lib.canReorder || !lib.dragging || !lib.insertion) return;
    event.preventDefault();
    void lib.dropAtSpot();
  }

  /**
   * The right click opens the card's menu at the pointer (the Menu key, which has none, under the card's « ⋯ » button); not
   * over the title being edited, which keeps the system's menu.
   */
  function contextmenu(event: MouseEvent) {
    if (renaming) return;
    event.preventDefault();
    menu?.show(pointOf(event));
  }

  /** Pointer down on the drag handle: the note (or the whole selection) goes out as PNG files. */
  function dragOutStart(event: PointerEvent) {
    startDragOut(event, {
      paths: () => lib.dragOutPaths(note.path),
      onphase: (phase) => (dragOut = phase),
      onerror: (message) => (lib.error = message),
    });
  }

  function startRename() {
    draft = note.title;
    renaming = true;
  }

  /** The focus is nowhere, or still in this card: it was not given to something else. */
  function focusFree(): boolean {
    const active = document.activeElement;
    return !active || active === document.body || !!item?.contains(active);
  }

  /**
   * Ends the in-place rename. `refocus` (the key ended it, not a click elsewhere): the focus goes back to the card, which
   * the field's removal would leave on the page. A renamed card is another one, focused by `onrenamed`. Never when the focus
   * went elsewhere meanwhile: what is being typed there would act on the card.
   */
  async function finishRename(commit: boolean, refocus = false) {
    if (!renaming) return;
    renaming = false;
    if (commit && draft.trim() !== note.title.trim()) {
      const path = await lib.retitle(note, draft);
      if (path) {
        await tick();
        if (focusFree()) onrenamed(path);
        return;
      }
    }
    if (!refocus) return;
    await tick();
    if (focusFree()) item?.querySelector<HTMLElement>('.card-open')?.focus({ preventScroll: true });
  }

  function renameKey(event: KeyboardEvent) {
    if (event.key === 'Enter') {
      event.preventDefault();
      void finishRename(true, true);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      void finishRename(false, true);
    }
  }
</script>

{#snippet thumb()}
  <span class="thumb" bind:this={host}>
    {#if src}
      <img {src} alt="" draggable="false" onload={noteDrawn} />
    {:else}
      <span class="thumb-placeholder" aria-hidden="true"></span>
    {/if}
  </span>
{/snippet}

<!-- The right click and the drag over are the pointer's extras: the keyboard has the card's menu and Alt + arrows. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<li
  bind:this={item}
  class="note-card"
  class:selected
  class:conflict={note.conflict}
  class:insert-before={insertion === 'before'}
  class:insert-after={insertion === 'after'}
  data-path={note.path}
  oncontextmenu={contextmenu}
  ondragover={dragover}
  ondragleave={dragleave}
  ondrop={drop}
>
  <label class="card-check" title={t('library.card.select', { title })}>
    <input
      type="checkbox"
      checked={selected}
      aria-label={t('library.card.select', { title })}
      onclick={check}
      onkeydown={boxKeydown}
    />
  </label>

  {#if renaming}
    <div class="card-open card-renaming">
      {@render thumb()}
      <!-- svelte-ignore a11y_autofocus -->
      <input
        class="rename-input"
        bind:this={input}
        bind:value={draft}
        aria-label={t('library.card.renameLabel')}
        autofocus
        onkeydown={renameKey}
        onblur={() => finishRename(true)}
      />
    </div>
  {:else}
    <button
      type="button"
      class="card-open"
      data-index={index}
      tabindex={active ? 0 : -1}
      draggable="true"
      aria-label={t('library.card.open', { title })}
      aria-describedby="card-binder-{index}"
      onclick={activate}
      onkeydown={keydown}
      onkeyup={keyup}
      onfocus={() => onfocuscard(index)}
      ondragstart={dragstart}
      ondragend={() => lib.endDrag()}
    >
      {@render thumb()}
      <span class="card-title" {title}>{title}</span>
      <span class="card-date">{formatDate(note.created, locale)}</span>
      <span
        class="card-binder"
        class:unsorted={!note.binder}
        id="card-binder-{index}"
        title={note.binder ? t('library.card.binder', { binder: note.binder }) : t('library.card.unsortedHint')}
      >
        {#if note.binder}
          <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true" focusable="false">
            <path d="M1.8 4h4.1l1.5 1.8h6.8v7.2H1.8z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
          </svg>
        {/if}
        <span class="card-binder-name">{note.binder || t('library.card.unsorted')}</span>
      </span>
    </button>
  {/if}

  {#if lib.dragOutSupported && !renaming}
    <button
      type="button"
      class="icon-button drag-handle"
      class:busy={dragOut !== 'idle'}
      tabindex="-1"
      aria-label={dragLabel}
      title={dragLabel}
      onpointerdown={dragOutStart}
    >
      <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false">
        <path d="M2 9v4.5h12V9M8 2v7.5M5 6.5 8 9.5l3-3" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
  {/if}
  {#if dragOut === 'preparing'}
    <span class="badge drag-status" role="status">
      {dragCount > 1 ? t('library.drag.preparingMany', { count: dragCount }) : t('library.drag.preparing')}
    </span>
  {/if}

  <button
    type="button"
    class="icon-button star"
    class:on={note.favorite}
    aria-label={note.favorite ? t('library.card.unfavorite') : t('library.card.favorite')}
    onclick={() => lib.toggleFavorite(note)}
  >
    <span aria-hidden="true">{note.favorite ? '★' : '☆'}</span>
  </button>

  <div class="card-menu">
    <Menu
      bind:this={menu}
      floating
      label={t('library.card.menu', { title })}
      menuLabel={menuContent?.label}
      heading={menuContent?.heading}
      items={menuContent?.items ?? []}
      onbeforeshow={buildMenu}
    />
  </div>

  {#if note.conflict}
    <span class="badge conflict-badge" title={t('library.card.conflictHint', { name: note.conflict.originalName })}>
      {t('library.card.conflict')}
    </span>
  {/if}

  {#if note.tags.length > 0}
    <ul class="chips" aria-label={t('library.tags')}>
      {#each note.tags as tag (tag)}
        {@const color = lib.tagColors.of(tag)}
        <li>
          <button
            type="button"
            class="chip"
            data-tag-color={color}
            aria-label={t('library.card.filterTag', { tag })}
            onclick={() => lib.showTag(tag)}
            >{#if color}<span class="tag-dot" aria-hidden="true"></span>{/if}{tag}</button
          >
        </li>
      {/each}
    </ul>
  {/if}
</li>
