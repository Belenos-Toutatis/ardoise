<script lang="ts">
  /**
   * Splitting the note in two (SPEC §4.4): at an instant of the timeline, or by a zone traced on
   * the page. What goes to the new note is highlighted on the page as the settings change; the
   * editor owns the state and the canvas.
   *
   * A note with a narration (Q29): at an instant, the sound stays whole here (the first choice) or is cut too, a slider
   * keeping words on each side of the cut in both notes (`lib/editor/split-sound.ts`). By zone it always stays whole.
   */
  import { tick } from 'svelte';
  import { canSplit, formatTimecode, type SplitMode, type SplitPreview } from '../../lib/editor/split';
  import { SOUND_OVERLAP, type SoundSplit } from '../../lib/editor/split-sound';
  import { currentLocale, t, tn } from '../../lib/i18n.svelte';
  import { clock } from '../narration/format';

  let {
    mode,
    range,
    at,
    hasZone,
    preview,
    title = $bindable(),
    dirty,
    narrated,
    soundWaits = false,
    cutSound = false,
    overlapMs = SOUND_OVERLAP.initial,
    sounds = null,
    busy,
    error,
    onmode,
    onat,
    oncutsound,
    onoverlap,
    onedittitle,
    onclearzone,
    onconfirm,
    oncancel,
  }: {
    mode: SplitMode;
    /** First and last sample time of the note; null when it has no stroke. */
    range: { min: number; max: number } | null;
    at: number;
    hasZone: boolean;
    preview: SplitPreview;
    /** Title of the new note. */
    title: string;
    /** The note has unsaved changes, which the split saves with it. */
    dirty: boolean;
    /** The note has a narration: it stays with the note, unless it is cut too. */
    narrated: boolean;
    /** Its sound is still in memory, to be saved with the note: it cannot be cut before. */
    soundWaits?: boolean;
    /** « Couper aussi le son » is chosen. */
    cutSound?: boolean;
    /** The sound kept on each side of the cut, milliseconds. */
    overlapMs?: number;
    /** What each note will hold of the sound when it is cut; null when it is not known. */
    sounds?: SoundSplit | null;
    busy: boolean;
    error: string | null;
    onmode: (mode: SplitMode) => void;
    onat: (at: number) => void;
    oncutsound?: (cut: boolean) => void;
    onoverlap?: (ms: number) => void;
    /** The user typed in the title field (it no longer follows the mode). */
    onedittitle: () => void;
    onclearzone: () => void;
    onconfirm: () => void;
    oncancel: () => void;
  } = $props();

  const step = $derived(range ? Math.max(1, Math.round((range.max - range.min) / 1000)) : 1);
  const ready = $derived(canSplit(preview) && title.trim() !== '');
  // A refusal is explained once the settings are chosen: always in time, after a zone in zone mode.
  const nothing = $derived((mode === 'time' || hasZone) && !canSplit(preview));
  const cutting = $derived(mode === 'time' && cutSound && !soundWaits);

  let soundLine = $state<HTMLElement | null>(null);

  /** Cuts the sound too: what this adds to the panel is shown, in a panel too short for all of it. */
  async function chooseCut() {
    oncutsound?.(true);
    await tick();
    soundLine?.scrollIntoView?.({ block: 'nearest' });
  }

  /** A length in words, to the tenth: « 2,5 secondes ». */
  function seconds(ms: number): string {
    const value = Math.round(ms / 100) / 10;
    return tn('editor.split.sound.seconds', value, { count: new Intl.NumberFormat(currentLocale()).format(value) });
  }

  const overlapText = $derived(overlapMs > 0 ? seconds(overlapMs) : t('editor.split.sound.overlapNone'));
  /** The length of a sound; in words under one second, where `0:00` would say that there is none. */
  const length = (ms: number) => (ms < 1000 ? seconds(Math.max(ms, 100)) : clock(ms));

  /** What each note will hold of the sound. */
  const soundText = $derived.by(() => {
    if (!cutting) return t('editor.split.narration');
    if (!sounds) return null;
    if (sounds.moved <= 0) return t('editor.split.sound.allHere');
    if (sounds.kept <= 0) return t('editor.split.sound.allMoved');
    const lengths = { kept: length(sounds.kept), moved: length(sounds.moved) };
    // Not « 0 seconde » for the few milliseconds left at an end of the sound.
    return sounds.shared >= 50
      ? t('editor.split.sound.parts', { ...lengths, shared: seconds(sounds.shared) })
      : t('editor.split.sound.partsApart', lengths);
  });
</script>

<section class="pane-block split-panel" aria-labelledby="editor-split-heading">
  <h3 class="pane-title" id="editor-split-heading">{t('editor.split.title')}</h3>

  {#if !range}
    <p class="muted small">{t('editor.split.empty')}</p>
    <div class="pane-actions">
      <button type="button" class="button small-button" onclick={oncancel}>{t('editor.split.close')}</button>
    </div>
  {:else}
    <div class="pane-actions" role="radiogroup" aria-label={t('editor.split.mode')}>
      <label class="choice">
        <input type="radio" name="split-mode" checked={mode === 'time'} disabled={busy} onchange={() => onmode('time')} />
        {t('editor.split.modeTime')}
      </label>
      <label class="choice">
        <input type="radio" name="split-mode" checked={mode === 'zone'} disabled={busy} onchange={() => onmode('zone')} />
        {t('editor.split.modeZone')}
      </label>
    </div>

    {#if mode === 'time'}
      <p class="muted small">{t('editor.split.timeHint')}</p>
      <label class="split-slider">
        <span class="visually-hidden">{t('editor.split.instant')}</span>
        <input
          type="range"
          min={range.min}
          max={range.max}
          {step}
          value={at}
          disabled={busy}
          aria-valuetext={formatTimecode(at)}
          oninput={(e) => onat(Number(e.currentTarget.value))}
        />
      </label>
      <p class="split-time" aria-live="polite">
        {t('editor.split.instantAt', { time: formatTimecode(at), total: formatTimecode(range.max) })}
      </p>
    {:else}
      <p class="muted small">{hasZone ? t('editor.split.zoneTraced') : t('editor.split.zoneHint')}</p>
      {#if hasZone}
        <div class="pane-actions">
          <button type="button" class="button small-button" disabled={busy} onclick={onclearzone}>{t('editor.split.retrace')}</button>
        </div>
      {/if}
    {/if}

    {#if mode === 'time' || hasZone}
      <p class="small split-counts" aria-live="polite">{t('editor.split.counts', { kept: preview.keptCount, moved: preview.movedCount })}</p>
    {/if}
    {#if nothing}
      <p class="small error" role="status">{t('editor.split.nothing')}</p>
    {/if}

    <label class="pane-row split-title">
      <span>{t('editor.split.newTitle')}</span>
      <input type="text" bind:value={title} disabled={busy} oninput={onedittitle} />
    </label>
    {#if narrated}
      {#if mode === 'time'}
        <div class="split-sound" role="radiogroup" aria-label={t('editor.split.sound.label')}>
          <label class="choice">
            <input type="radio" name="split-sound" value="whole" checked={!cutting} disabled={busy} onchange={() => oncutsound?.(false)} />
            {t('editor.split.sound.whole')}
          </label>
          <label class="choice">
            <input type="radio" name="split-sound" value="cut" checked={cutting} disabled={busy || soundWaits} onchange={chooseCut} />
            {t('editor.split.sound.cut')}
          </label>
        </div>
        {#if soundWaits}
          <p class="muted small" data-slot="split-sound-waits">{t('editor.split.sound.waits')}</p>
        {/if}
        {#if cutting}
          <label class="split-slider">
            <span class="small">{t('editor.split.sound.overlap')}</span>
            <input
              type="range"
              data-field="sound-overlap"
              min={SOUND_OVERLAP.min}
              max={SOUND_OVERLAP.max}
              step={SOUND_OVERLAP.step}
              value={overlapMs}
              disabled={busy}
              aria-valuetext={overlapText}
              oninput={(e) => onoverlap?.(Number(e.currentTarget.value))}
            />
          </label>
          <p class="split-time" data-slot="sound-overlap" aria-hidden="true">{overlapText}</p>
        {/if}
      {/if}
      {#if soundText}
        <p class="muted small" data-slot="split-narration" aria-live="polite" bind:this={soundLine}>{soundText}</p>
      {/if}
    {/if}
    {#if dirty}
      <p class="muted small">{t('editor.split.dirtyHint')}</p>
    {/if}
    {#if error}
      <p class="banner error inline" role="alert">{t('editor.split.error', { message: error })}</p>
    {/if}

    <div class="pane-actions">
      <button type="button" class="button small-button primary" disabled={!ready || busy} onclick={onconfirm}>
        {busy ? t('editor.split.running') : t('editor.split.confirm')}
      </button>
      <button type="button" class="button small-button" disabled={busy} onclick={oncancel}>{t('library.cancel')}</button>
    </div>
  {/if}
</section>

<style>
  .split-slider input {
    width: 100%;
    accent-color: var(--accent);
  }

  .split-time {
    font-variant-numeric: tabular-nums;
    font-weight: 600;
  }

  .split-sound {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }

  .split-title input {
    flex: 1;
    min-width: 0;
    padding: 0.3rem 0.5rem;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--surface);
    color: var(--text);
    font: inherit;
  }

  .choice {
    display: flex;
    align-items: center;
    gap: 0.3rem;
    font-size: 0.875rem;
    cursor: pointer;
  }
</style>
