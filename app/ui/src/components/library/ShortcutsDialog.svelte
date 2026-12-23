<script lang="ts">
  /**
   * The library's keyboard shortcuts in a small window (docs/questions.md Q29, point 6), opened by the « Raccourcis »
   * button of the header or by `?`; Escape closes it, and the focus goes back where it was (`Modal`). The list is the
   * table of `lib/library-shortcuts.ts`, rendered as the help tab of the editor and of live mode renders theirs.
   */
  import { t } from '../../lib/i18n.svelte';
  import { LIBRARY_SHORTCUTS } from '../../lib/library-shortcuts';
  import Modal from '../Modal.svelte';
  import ShortcutsHelp from '../side/ShortcutsHelp.svelte';

  let { onclose }: { onclose: () => void } = $props();
</script>

<Modal title={t('library.keys.title')} {onclose}>
  <div data-dialog="library-shortcuts">
    <ShortcutsHelp where="library" shortcuts={LIBRARY_SHORTCUTS} />
    <div class="actions close">
      <button type="button" class="button primary" data-autofocus onclick={onclose}>{t('common.close')}</button>
    </div>
  </div>
</Modal>

<style>
  /* In a low window the list scrolls under the button, which stays where it can be seen (it has the focus). */
  .close {
    position: sticky;
    bottom: -1.5rem;
    justify-content: flex-end;
    margin: 0.75rem 0 -1.5rem;
    padding: 0.75rem 0 1.5rem;
    background: var(--surface);
  }
</style>
