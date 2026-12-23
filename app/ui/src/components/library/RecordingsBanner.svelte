<script lang="ts">
  /**
   * The recordings of the microphone whose sound did not reach its notes: Ardoise was closed, killed or cut off before,
   * or the notes could not take it (`narration/kept.rs`). Each is a sound file of this PC: it can be shown in the
   * Explorer, removed (asked once more), or left there without being announced any more. Nothing shows when there is none, but for
   * what went wrong with the last one.
   */
  import { api, errorMessage } from '../../lib/api';
  import { currentLocale, t } from '../../lib/i18n.svelte';
  import type { LibraryState } from '../../lib/library-state.svelte';
  import type { KeptRecording } from '../../lib/video';
  import { clock } from '../narration/format';

  let { lib }: { lib: LibraryState } = $props();

  let recordings = $state.raw<KeptRecording[]>([]);
  let confirming = $state<string | null>(null);
  let busy = $state(false);
  let error = $state<string | null>(null);
  /** Bumped by each load: only the latest answer counts. */
  let request = 0;

  async function load() {
    const mine = ++request;
    try {
      const found = await api.keptRecordings();
      if (mine === request) recordings = found;
    } catch {
      // Nothing readable: nothing to announce.
      if (mine === request) recordings = [];
    }
  }

  // Again whenever the library is read again: coming back from live mode does.
  $effect(() => {
    void lib.listing;
    void load();
  });

  function nameOf(recording: KeptRecording): string {
    return recording.note === null ? t('narration.kept.live') : t('narration.kept.note', { title: recording.note });
  }

  function detailOf(recording: KeptRecording): string {
    const format = new Intl.DateTimeFormat(currentLocale(), { dateStyle: 'long', timeStyle: 'short' });
    const date = format.format(new Date(recording.startedAt));
    return recording.durationMs === null
      ? t('narration.kept.date', { date })
      : t('narration.kept.dateLength', { date, duration: clock(recording.durationMs) });
  }

  async function run(work: () => Promise<void>) {
    busy = true;
    error = null;
    try {
      await work();
    } catch (problem) {
      error = errorMessage(problem);
    } finally {
      confirming = null;
      busy = false;
      void load();
    }
  }
</script>

{#if recordings.length > 0 || error}
  <div class="banner notice recordings-banner" role="status" data-slot="recordings-banner">
    {#if recordings.length > 0}
      <strong>{t('narration.kept.title', { count: recordings.length })}</strong>
      <p>{t('narration.kept.message')}</p>
    {/if}
    {#if error}
      <p class="error" role="alert">{error}</p>
      <button type="button" class="button" data-action="recording-error-dismiss" onclick={() => (error = null)}>{t('library.dismiss')}</button>
    {/if}
    <ul>
      {#each recordings as recording (recording.file)}
        <li data-recording={recording.file}>
          <span class="name">
            {nameOf(recording)}
            <span class="muted small">— {detailOf(recording)}</span>
            <span class="path muted small">{recording.path}</span>
            {#if recording.cut}
              <span class="cut small" data-slot="recording-cut">{t('narration.kept.cut')}</span>
            {/if}
          </span>
          {#if confirming === recording.file}
            <span class="muted small">{t('narration.kept.deleteConfirm')}</span>
            <button
              type="button"
              class="button danger"
              data-action="recording-delete-yes"
              disabled={busy}
              onclick={() => run(() => api.keptRecordingSettle(recording.file, 'delete'))}
            >
              {t('narration.kept.deleteYes')}
            </button>
            <button type="button" class="button" disabled={busy} onclick={() => (confirming = null)}>{t('narration.kept.deleteNo')}</button>
          {:else}
            <button
              type="button"
              class="button primary"
              data-action="recording-show"
              disabled={busy}
              onclick={() => run(() => api.keptRecordingShow(recording.file))}
            >
              {t('narration.kept.show')}
            </button>
            <button
              type="button"
              class="button ghost"
              data-action="recording-keep"
              title={t('narration.kept.keepHint')}
              disabled={busy}
              onclick={() => run(() => api.keptRecordingSettle(recording.file, 'keep'))}
            >
              {t('narration.kept.keep')}
            </button>
            <button
              type="button"
              class="button ghost"
              data-action="recording-delete"
              disabled={busy}
              onclick={() => (confirming = recording.file)}
            >
              {t('narration.kept.delete')}
            </button>
          {/if}
        </li>
      {/each}
    </ul>
  </div>
{/if}

<style>
  .recordings-banner {
    margin: 0 0 1rem;
  }

  ul {
    list-style: none;
    margin: 0.5rem 0 0;
    padding: 0;
  }

  li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
    padding: 0.25rem 0;
  }

  .name {
    flex: 1 1 16rem;
    min-width: 0;
  }

  .path,
  .cut {
    display: block;
    overflow-wrap: anywhere;
  }
</style>
