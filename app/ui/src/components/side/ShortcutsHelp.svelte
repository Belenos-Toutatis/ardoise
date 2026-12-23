<script lang="ts">
  /**
   * The Aide tab's content (milestone M16; docs/design/side-panel.md, §2 "Help, share block"): the window's shortcuts,
   * rendered from its table (`lib/editor/shortcuts.ts`, `lib/live-shortcuts.ts`), which the tests confront with the
   * keys the window really handles. The entries without a group first, then one `h4` and list per group present.
   * Each entry is a `dt[data-shortcut]` with the chords it shows (one per display, duplicates merged, separated by
   * « , »; each chord as `<kbd>Ctrl</kbd> + <kbd>Z</kbd>` in a `span.chord`) or the text of its `keysLabel`, and a `dd`
   * with what it does. The look of the block, of `dl.keys` and of `kbd` is the pane's (`SidePanel.svelte`); only what
   * is specific to the help is scoped here. Above the shortcuts, the button that opens the user guide (also F1, listed
   * with the shortcuts), with what happens when the guide is not next to the executable.
   *
   * `where` « library » (docs/questions.md Q29, point 6): the content of the library's small window of shortcuts
   * (`library/ShortcutsDialog.svelte`), its table (`lib/library-shortcuts.ts`) in groups alone, each under its heading;
   * the window has the title and the header has the « Guide » button, so neither is repeated here.
   */
  import { openGuide } from '../../lib/guide.svelte';
  import { t } from '../../lib/i18n.svelte';
  import { chordParts, SHORTCUT_GROUPS, type Shortcut } from '../../lib/shortcuts';
  import type { SideWhere } from '../../lib/side-panel.svelte';

  let { where, shortcuts }: { where: SideWhere | 'library'; shortcuts: readonly Shortcut<object>[] } = $props();

  const main = $derived(shortcuts.filter((entry) => !entry.group));
  const groups = $derived(
    SHORTCUT_GROUPS.map((group) => ({ group, entries: shortcuts.filter((entry) => entry.group === group) })).filter(
      ({ entries }) => entries.length > 0,
    ),
  );

  /** The chords an entry shows, as parts: the keys not marked hidden, one per display (duplicates merged). */
  function chordsOf(entry: Shortcut<object>): string[][] {
    const seen = new Set<string>();
    const chords: string[][] = [];
    for (const key of entry.keys) {
      if (key.shown === false) continue;
      const parts = chordParts(key.chord);
      const display = parts.join('\u0000');
      if (seen.has(display)) continue;
      seen.add(display);
      chords.push(parts);
    }
    return chords;
  }
</script>

{#snippet list(entries: readonly Shortcut<object>[])}
  <dl class="keys">
    {#each entries as entry (entry.id)}
      <dt data-shortcut={entry.id}>
        {#if entry.keysLabel}
          {t(entry.keysLabel)}
        {:else}
          {#each chordsOf(entry) as parts, i (i)}
            {#if i > 0}{', '}{/if}
            <span class="chord">
              {#each parts as part, j (j)}
                {#if j > 0}{' + '}{/if}<kbd>{part}</kbd>
              {/each}
            </span>
          {/each}
        {/if}
      </dt>
      <dd>{t(entry.label)}</dd>
    {/each}
  </dl>
{/snippet}

{#if where === 'library'}
  <div class="library-keys" data-section="shortcuts">
    {#each groups as { group, entries } (group)}
      <h3>{t(`side.help.${group}`)}</h3>
      {@render list(entries)}
    {/each}
    <p class="note">{t('library.keys.typing')}</p>
  </div>
{:else}
  <section class="pane-block" data-section="guide" aria-label={t('guide.label')}>
    <div class="pane-actions">
      <button type="button" class="button" data-action="open-guide" onclick={() => void openGuide('guide')}>{t('guide.open')}</button>
    </div>
    <p class="guide-hint">{t('guide.openHint')}</p>
  </section>

  <section class="pane-block" data-section="shortcuts" aria-labelledby="side-help-title-{where}">
    <h3 class="pane-title" id="side-help-title-{where}">{t(where === 'editor' ? 'side.help.editor' : 'side.help.live')}</h3>
    {@render list(main)}
    {#each groups as { group, entries } (group)}
      <h4>{t(`side.help.${group}`)}</h4>
      {@render list(entries)}
    {/each}
    <p class="pane-help">{t(where === 'editor' ? 'side.help.typingEditor' : 'side.help.typingLive')}</p>
  </section>
{/if}

<style>
  .guide-hint {
    color: var(--muted);
    font-size: 0.8rem;
  }

  /* A chord is not broken across lines; two chords of one entry may wrap between them. */
  .chord {
    white-space: nowrap;
  }

  /* The heading of a group (« Pendant une relecture »): below a block title in rank, set off from the list before it. */
  h4 {
    margin: 0.35rem 0 0;
    color: var(--text);
    font-size: 0.8rem;
    font-weight: 600;
  }

  /* The library's window has no side pane around it: the look of its lists and keys (the pane's, in `SidePanel.svelte`). */
  .library-keys h3 {
    margin: 0.9rem 0 0.4rem;
    font-size: 0.9rem;
  }

  .library-keys dl {
    display: grid;
    /* The same columns in every group. */
    grid-template-columns: 40% 1fr;
    gap: 0.35rem 1rem;
    margin: 0;
    font-size: 0.875rem;
  }

  .library-keys dd {
    margin: 0;
    color: var(--muted);
  }

  .library-keys kbd {
    padding: 0 0.3rem;
    border: 1px solid var(--border);
    border-bottom-width: 2px;
    border-radius: 4px;
    background: var(--surface-2);
    font: inherit;
    font-size: 0.8rem;
  }

  .library-keys .note {
    margin: 0.9rem 0 0;
    color: var(--muted);
    font-size: 0.8rem;
  }
</style>
