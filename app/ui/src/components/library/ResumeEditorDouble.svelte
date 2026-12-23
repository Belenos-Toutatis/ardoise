<script lang="ts">
  /**
   * Stands in for `Editor` in the tests of the library: shows the note it was given, and the bookmark it was opened at,
   * and lets the test press « Reprendre en mode direct » and the back button. Never part of the app.
   */
  let {
    path,
    focus = null,
    onclose,
    onresume,
  }: { path: string; focus?: { id: string } | null; onclose: () => void; onresume?: (path: string) => void } = $props();
</script>

<div data-double="editor" data-path={path} data-focus={focus?.id ?? ''} data-can-resume={onresume ? 'yes' : 'no'}>
  <button type="button" data-double-close="editor" onclick={onclose}>back</button>
  <button type="button" data-double-resume="editor" onclick={() => onresume?.(path)}>resume</button>
</div>
