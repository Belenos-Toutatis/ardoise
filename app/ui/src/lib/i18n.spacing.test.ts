// @vitest-environment jsdom
// French typography in the loaded catalogue. The other tests read it with ordinary spaces (test-setup.ts).
import { describe, expect, it, vi } from 'vitest';
import { frenchSpacing } from './i18n-core';
import { setLocale, t } from './i18n.svelte';

vi.unmock('./i18n-core');

describe('French spacing', () => {
  it('keeps punctuation with its word, narrow before the double signs', () => {
    expect(frenchSpacing({ a: { b: 'Note : « Liste » ; fini ? Oui !' } })).toEqual({
      a: { b: 'Note\u00a0: «\u00a0Liste\u00a0»\u202f; fini\u202f? Oui\u202f!' },
    });
    // Nothing to do without a space, and « http:// » is not punctuation.
    expect(frenchSpacing({ a: 'http://a?b=1;c' })).toEqual({ a: 'http://a?b=1;c' });
    expect(frenchSpacing({ a: { b: 'x : y' }, c: 'x : y' }, ['a'])).toEqual({ a: { b: 'x : y' }, c: 'x\u00a0: y' });
  });

  it('is applied to the French catalogue alone, and not to the words written into the files', () => {
    setLocale('fr');
    expect(t('export.subjectNote', { title: 'A : b' })).toBe('Note\u00a0: A : b');
    expect(t('handwriting.export.labels.tags')).toBe('Étiquettes :');
    setLocale('en');
    expect(t('export.subjectNote', { title: 'x' })).not.toMatch(/[\u00a0\u202f]/);
  });
});
