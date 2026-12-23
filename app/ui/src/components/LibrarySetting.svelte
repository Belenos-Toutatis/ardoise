<script lang="ts">
  /**
   * Settings › library folder (milestone M10). Picking another folder no longer switches at
   * once: like the first-run wizard, the settings first show what the folder holds (an existing
   * library or a new one, how many notes), and switch only once the user confirms.
   */
  import { api, errorMessage, type AppState, type LibraryInspection } from '../lib/api';
  import { question } from '../lib/focus';
  import { t } from '../lib/i18n.svelte';
  import { pickFolder } from '../lib/library';
  import { sameFolder } from '../lib/library-choice';
  import { workInProgress } from '../lib/work';
  import LibraryFolderFacts from './LibraryFolderFacts.svelte';

  /** `workBusy`: the library is running an operation on its notes (its paths are relative to this library's folder). */
  let { app, onchange, workBusy = false }: { app: AppState; onchange: (next: AppState) => void; workBusy?: boolean } = $props();

  let chosen = $state<{ folder: string; inspection: LibraryInspection } | null>(null);
  let changeButton = $state<HTMLButtonElement>();
  let error = $state<string | null>(null);
  let busy = $state(false);

  /** Work under way would go on in the new library, with paths read from the old one: no switching meanwhile. */
  const working = () => workBusy || workInProgress();

  const current = $derived(chosen !== null && sameFolder(chosen.folder, app.library));

  async function choose() {
    if (busy || working()) return;
    busy = true;
    error = null;
    try {
      const folder = await pickFolder(t('wizard.pickerTitle'));
      if (!folder) return;
      chosen = { folder, inspection: await api.inspectLibrary(folder) };
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  async function confirm() {
    if (!chosen || busy || working()) return;
    busy = true;
    error = null;
    try {
      onchange(await api.setLibrary(chosen.folder));
      chosen = null;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="field">
  <span>{t('settings.library')}</span>
  <code>{app.library}</code>
  <button bind:this={changeButton} class="button" data-action="change-library" disabled={busy || working()} onclick={choose}>{t('common.change')}</button>
</div>
{#if working()}
  <p class="muted small" role="status">{t('settings.librarySwitch.working')}</p>
{/if}

{#if chosen}
  <div
    class="confirm library-switch"
    role="alertdialog"
    aria-label={t('settings.librarySwitch.title')}
    use:question={{ oncancel: () => (chosen = null), back: () => changeButton }}
  >
    <LibraryFolderFacts folder={chosen.folder} inspection={chosen.inspection} />
    {#if current}
      <p class="small">{t('settings.librarySwitch.current')}</p>
      <div class="actions">
        <button class="button" data-cancel onclick={() => (chosen = null)}>{t('common.close')}</button>
      </div>
    {:else}
      <p class="muted small">{t('settings.librarySwitch.hint', { machine: app.machine })}</p>
      <div class="actions">
        <button class="button primary" disabled={busy || working()} onclick={confirm}>{t('settings.librarySwitch.confirm')}</button>
        <button class="button" data-cancel onclick={() => (chosen = null)}>{t('settings.cancel')}</button>
      </div>
    {/if}
  </div>
{/if}

{#if error}
  <p class="error" role="alert">{t('errors.library', { message: error })}</p>
{/if}

<style>
  .library-switch {
    margin-bottom: 1rem;
  }
</style>
