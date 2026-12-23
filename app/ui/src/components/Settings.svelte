<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { api, errorMessage, genericError, type AppState, type ThemePreference } from '../lib/api';
  import { panelFocus } from '../lib/focus';
  import { t } from '../lib/i18n.svelte';
  import { tablet } from '../lib/tablet-state.svelte';
  import LanguagePicker from './LanguagePicker.svelte';
  import MicrophonePicker from './narration/MicrophonePicker.svelte';
  import AboutSection from './AboutSection.svelte';
  import AssistantSection from './AssistantSection.svelte';
  import HandwritingSection from './HandwritingSection.svelte';
  import LibrarySetting from './LibrarySetting.svelte';
  import OpenH264Section from './OpenH264Section.svelte';
  import PenTouchSection from './PenTouchSection.svelte';
  import SharePortSection from './SharePortSection.svelte';
  import KnownTablets from './tablet/KnownTablets.svelte';
  import TabletSettings from './tablet/TabletSettings.svelte';

  let { app, onchange, onclose, ontest, workBusy = false }: {
    app: AppState;
    onchange: (next: AppState) => void;
    onclose: () => void;
    /** Opens the tablet test. */
    ontest?: () => void;
    /** The library is running an operation on its notes: the library folder cannot be changed meanwhile. */
    workBusy?: boolean;
  } = $props();

  let error = $state<string | null>(null);
  /** A tablet is known (from the window's shared tablet status). */
  const hasTablet = $derived(tablet.known.length > 0);

  /** The automatic export as being edited; saved with its button. */
  let autoDraft = $state(untrack(() => ({ ...app.autoExport })));
  let autoError = $state<string | null>(null);
  let autoSaved = $state(false);
  let autoSaving = $state(false);
  const autoChanged = $derived(autoDraft.format !== app.autoExport.format || autoDraft.folder !== app.autoExport.folder);

  onMount(() => tablet.start());

  /** Runs a change of the settings; false when it was refused (the error is shown). */
  async function run(action: () => Promise<AppState>): Promise<boolean> {
    error = null;
    try {
      onchange(await action());
      return true;
    } catch (e) {
      error = errorMessage(e);
      return false;
    }
  }

  async function saveAutoExport() {
    autoError = null;
    autoSaved = false;
    autoSaving = true;
    try {
      const next = await api.setAutoExport({ format: autoDraft.format, folder: autoDraft.folder });
      autoDraft = { ...next.autoExport };
      onchange(next);
      autoSaved = true;
    } catch (e) {
      autoError = errorMessage(e);
    } finally {
      autoSaving = false;
    }
  }

  async function selectTheme(event: Event) {
    const select = event.currentTarget as HTMLSelectElement;
    const theme = select.value as ThemePreference;
    // A refused save changes nothing: the field must not go on showing the choice.
    if (!(await run(() => api.setTheme(theme)))) select.value = app.theme;
  }
</script>

<aside class="panel" aria-label={t('settings.title')} use:panelFocus>
  <header class="panel-header">
    <h2>{t('settings.title')}</h2>
    <button class="button ghost" data-panel-close onclick={onclose}>{t('common.close')}</button>
  </header>

  <!-- At the top and staying there while the panel scrolls: a refused change is seen from any section. -->
  {#if error}
    <p class="error panel-error" role="alert">{genericError(error)}</p>
  {/if}

  <LanguagePicker {app} {onchange} onerror={(message) => (error = message)} />

  <label class="field">
    <span>{t('settings.theme')}</span>
    <select value={app.theme} onchange={selectTheme}>
      <option value="system">{t('settings.themeSystem')}</option>
      <option value="light">{t('settings.themeLight')}</option>
      <option value="dark">{t('settings.themeDark')}</option>
    </select>
  </label>

  <LibrarySetting {app} {onchange} {workBusy} />

  <section class="settings-section" aria-labelledby="settings-tablet">
    <h3 id="settings-tablet">{t('settings.tablet')}</h3>
    <KnownTablets detailed emptyText onerror={(message) => (error = message)} />
    {#if hasTablet}
      <h4 class="options-title">{t('tablet.options.title')}</h4>
      <!-- The same list and the same options as the tablet panel's « Settings » tab; the Slate's name and clock stay there. -->
      <TabletSettings manage={false} />
    {/if}
    <!-- The guided test is the Slate's: the blackboard has none. -->
    {#if ontest && (tablet.slate || !tablet.board)}
      <div class="actions">
        <button class="button" onclick={ontest}>{t('settings.tabletTest')}</button>
      </div>
    {/if}
  </section>

  <section class="settings-section" aria-labelledby="settings-auto-export">
    <h3 id="settings-auto-export">{t('settings.autoExport.title')}</h3>
    <p class="muted small">{t('settings.autoExport.hint')}</p>
    <form
      onsubmit={(event) => {
        event.preventDefault();
        void saveAutoExport();
      }}
    >
      <div class="field" role="radiogroup" aria-label={t('settings.autoExport.format')}>
        <span>{t('settings.autoExport.format')}</span>
        {#each ['off', 'pdf', 'png'] as const as format (format)}
          <label class="choice">
            <input
              type="radio"
              name="auto-export-format"
              value={format}
              bind:group={autoDraft.format}
              oninput={() => (autoSaved = false)}
            />
            {t(`settings.autoExport.${format}`)}
          </label>
        {/each}
      </div>
      <label class="field">
        <span>{t('settings.autoExport.folder')}</span>
        <input
          class="text-input"
          type="text"
          bind:value={autoDraft.folder}
          aria-describedby="settings-auto-export-folder-hint"
          oninput={() => (autoSaved = false)}
        />
        <span id="settings-auto-export-folder-hint" class="muted small field-hint">{t('settings.autoExport.folderHint')}</span>
      </label>
      <div class="actions">
        <button type="submit" class="button primary" disabled={!autoChanged || autoSaving}>{t('settings.autoExport.save')}</button>
      </div>
    </form>
    {#if autoSaved}
      <p class="muted small" role="status">{t('settings.autoExport.saved')}</p>
    {/if}
    {#if autoError}
      <p class="error" role="alert">{genericError(autoError)}</p>
    {/if}
  </section>

  <section class="settings-section" aria-labelledby="settings-microphone">
    <h3 id="settings-microphone">{t('settings.microphone.title')}</h3>
    <p class="muted small">{t('settings.microphone.hint')}</p>
    <MicrophonePicker device={app.microphone} monitor onchange={(device) => run(() => api.setMicrophone(device))} />
  </section>

  <SharePortSection />

  <OpenH264Section />

  <PenTouchSection />

  <HandwritingSection />

  <AssistantSection />

  <AboutSection version={app.version} />

  <dl class="facts">
    <dt>{t('settings.machine')}</dt>
    <dd>{app.machine}</dd>
    <dt>{t('settings.settingsFile')}</dt>
    <dd><code>{app.settingsPath}</code></dd>
  </dl>

</aside>

<style>
  .panel-error {
    position: sticky;
    top: 0;
    z-index: 1;
    margin: 0.5rem 0 0;
    padding: 0.5rem 0.75rem;
    border-radius: var(--radius);
    background: var(--danger-bg);
  }

  .options-title {
    margin: 1rem 0 0.4rem;
    font-size: 0.9rem;
  }
</style>
