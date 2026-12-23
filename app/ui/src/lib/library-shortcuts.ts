/**
 * The library's keyboard shortcuts as data (docs/questions.md Q29, point 6; docs/design/side-panel.md, §6): what its
 * small window shows (the « Raccourcis » button, `?`), and what `sweepShortcuts` confronts with the mappings of
 * `lib/library-keys.ts` in both directions (`library-shortcuts.test.ts`). `does` is the command of the mapping
 * (`deselect`, `close`, `help`… for `clearSelection`, `closePanel` or a dialog's closing, `help`), `clearSearch` for the
 * search field's Escape, `quit` for Ctrl + Q and `guide` for F1 (which `App.svelte` answers).
 *
 * Entries in the order of the help, in groups; a key with `shown: false` is a variant the mappings take too and stays out
 * of the help. Two entries have no key to sweep, only their text: the clicks with Ctrl or Shift, and the keys of Windows
 * that open a card's menu (the web view turns them into a right click). `Library.shortcuts.test.ts` runs a probe per entry in
 * the mounted library.
 */
import type { Chord, LibraryKeyContext, Shortcut, ShortcutGroup, ShortcutKey } from './shortcuts';

type Key = ShortcutKey<LibraryKeyContext>;
type When = Partial<LibraryKeyContext>;

/** The contexts the sweep runs the table in: a dialog holds the focus, so the other places have none. */
export const LIBRARY_KEY_CONTEXTS: readonly LibraryKeyContext[] = contexts();

function contexts(): LibraryKeyContext[] {
  const both = [false, true];
  const all: LibraryKeyContext[] = [];
  for (const selection of both) {
    for (const panel of both) {
      for (const reorder of both) {
        for (const at of ['page', 'card', 'box', 'search'] as const) {
          const typing = at === 'search';
          for (const query of typing ? both : [false]) {
            all.push({ at, typing, onNote: at === 'card' || at === 'box', query, selection, reorder, panel, dialog: false });
          }
        }
        all.push({ at: 'page', typing: false, onNote: false, query: false, selection, reorder, panel, dialog: true });
      }
    }
  }
  return all;
}

const label = (id: string) => `library.keys.list.${id}`;
/** A key the help shows. */
const key = (chord: Chord, does: string, when?: When): Key => ({ chord, does, in: when });
/** A variant the mappings take too, which the help leaves out. */
const variant = (chord: Chord, does: string, when?: When): Key => ({ chord, does, in: when, shown: false });
/** The variants of a key that takes any modifier: every one but the chords listed apart. */
const anyModifier = (name: string, does: string, when: When): Key[] => [
  variant({ key: name, shift: true }, does, when),
  variant({ key: name, ctrl: true, shift: 'any' }, does, when),
  variant({ key: name, alt: true, shift: 'any' }, does, when),
];

/** An entry of the group `group`. */
function entry(group: ShortcutGroup, id: string, keys: readonly Key[], keysLabel?: string): Shortcut<LibraryKeyContext> {
  return { id, label: label(id), group, keys, keysLabel };
}

/** No dialog; no text field either. */
const open: When = { dialog: false };
const outside: When = { dialog: false, typing: false };
const card: When = { at: 'card' };

const ARROWS = ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'] as const;
/** Those that move a card with Alt, in a binder in its own order. */
const MOVING = ['ArrowLeft', 'ArrowRight', 'Home', 'End'] as const;

export const LIBRARY_SHORTCUTS: readonly Shortcut<LibraryKeyContext>[] = [
  entry('open', 'find', [key({ key: 'f', ctrl: true }, 'find', open)]),
  entry('open', 'clearSearch', [
    key({ key: 'Escape' }, 'clearSearch', { at: 'search', query: true }),
    ...anyModifier('Escape', 'clearSearch', { at: 'search', query: true }),
  ]),
  entry('open', 'newNote', [key({ key: 'n', ctrl: true }, 'newNote', open)]),
  entry('open', 'open', [key({ key: 'Enter' }, 'open', card), variant({ key: 'Enter', alt: true }, 'open', card)]),
  entry('open', 'print', [key({ key: 'p', ctrl: true }, 'print', open), variant({ key: 'p', ctrl: true, shift: true }, 'print', open)]),
  entry('open', 'navigate', [
    ...ARROWS.map((name) => key({ key: name }, 'navigate', card)),
    ...ARROWS.map((name) => variant({ key: name, ctrl: true }, 'navigate', card)),
    // Alt moves the card in a binder in its own order (`move`); elsewhere, and up and down everywhere, it is an arrow.
    variant({ key: 'ArrowUp', alt: true }, 'navigate', card),
    variant({ key: 'ArrowDown', alt: true }, 'navigate', card),
    ...MOVING.map((name) => variant({ key: name, alt: true }, 'navigate', { at: 'card', reorder: false })),
  ]),

  entry('select', 'toggle', [
    key({ key: ' ' }, 'toggle', card),
    key({ key: 'Enter', ctrl: true }, 'toggle', card),
    variant({ key: ' ', ctrl: true }, 'toggle', card),
    variant({ key: ' ', alt: true }, 'toggle', card),
  ]),
  entry('select', 'range', [
    key({ key: ' ', shift: true }, 'range', card),
    key({ key: 'Enter', shift: true }, 'range', card),
    variant({ key: ' ', ctrl: true, shift: true }, 'range', card),
    variant({ key: ' ', alt: true, shift: true }, 'range', card),
    variant({ key: 'Enter', ctrl: true, shift: true }, 'range', card),
    variant({ key: 'Enter', alt: true, shift: true }, 'range', card),
  ]),
  entry(
    'select',
    'extend',
    [
      ...ARROWS.map((name) => key({ key: name, shift: true }, 'extend', card)),
      ...ARROWS.map((name) => variant({ key: name, ctrl: true, shift: true }, 'extend', card)),
      variant({ key: 'ArrowUp', alt: true, shift: true }, 'extend', card),
      variant({ key: 'ArrowDown', alt: true, shift: true }, 'extend', card),
      ...MOVING.map((name) => variant({ key: name, alt: true, shift: true }, 'extend', { at: 'card', reorder: false })),
    ],
    'shortcuts.keys.shiftArrowsEnds',
  ),
  entry('select', 'clicks', [], 'shortcuts.keys.clicks'),
  entry('select', 'selectAll', [
    key({ key: 'a', ctrl: true }, 'selectAll', outside),
    variant({ key: 'a', ctrl: true, shift: true }, 'selectAll', card),
  ]),
  entry('select', 'deselect', [
    key({ key: 'Escape', shift: 'any' }, 'deselect', { selection: true, dialog: false, typing: false }),
    variant({ key: 'Escape', ctrl: true, shift: 'any' }, 'deselect', { at: 'card', selection: true }),
    variant({ key: 'Escape', alt: true, shift: 'any' }, 'deselect', { at: 'card', selection: true }),
  ]),

  entry('organise', 'rename', [key({ key: 'F2' }, 'rename', { onNote: true }), ...anyModifier('F2', 'rename', { onNote: true })]),
  entry('organise', 'trash', [
    key({ key: 'Delete' }, 'trash', card),
    key({ key: 'Delete' }, 'trash', { at: 'box', selection: true }),
    key({ key: 'Delete' }, 'trash', { at: 'page', selection: true, dialog: false }),
    ...anyModifier('Delete', 'trash', card),
    ...anyModifier('Delete', 'trash', { at: 'box', selection: true }),
  ]),
  entry('organise', 'move', [
    ...MOVING.map((name) => key({ key: name, alt: true }, 'move', { at: 'card', reorder: true })),
    ...MOVING.map((name) => variant({ key: name, alt: true, shift: true }, 'move', { at: 'card', reorder: true })),
  ]),
  entry('organise', 'undo', [key({ key: 'z', ctrl: true }, 'undo', outside)]),
  entry('organise', 'cardMenu', [], 'shortcuts.keys.menuKey'),

  entry('windows', 'help', [key({ key: '?', shift: 'any' }, 'help', outside)]),
  entry('windows', 'close', [
    // Escape: the dialog on top; else the panel, once nothing else takes the key (the search's text, a selection).
    key({ key: 'Escape', shift: 'any' }, 'close', { dialog: true }),
    key({ key: 'Escape', shift: 'any' }, 'close', { panel: true, dialog: false, typing: false, selection: false }),
    key({ key: 'Escape', shift: 'any' }, 'close', { panel: true, at: 'search', query: false }),
    variant({ key: 'Escape', ctrl: true, shift: 'any' }, 'close', { dialog: true }),
    variant({ key: 'Escape', alt: true, shift: 'any' }, 'close', { dialog: true }),
    // With Ctrl or Alt, a selection does not take the key from the window (only from a card).
    ...(['page', 'box'] as const).flatMap((at) => [
      variant({ key: 'Escape', ctrl: true, shift: 'any' }, 'close', { at, panel: true, dialog: false }),
      variant({ key: 'Escape', alt: true, shift: 'any' }, 'close', { at, panel: true, dialog: false }),
    ]),
    variant({ key: 'Escape', ctrl: true, shift: 'any' }, 'close', { at: 'card', panel: true, selection: false }),
    variant({ key: 'Escape', alt: true, shift: 'any' }, 'close', { at: 'card', panel: true, selection: false }),
    variant({ key: 'Escape', ctrl: true, shift: 'any' }, 'close', { panel: true, at: 'search', query: false }),
    variant({ key: 'Escape', alt: true, shift: 'any' }, 'close', { panel: true, at: 'search', query: false }),
    key({ key: 'w', ctrl: true }, 'close', { dialog: true }),
    key({ key: 'F4', ctrl: true }, 'close', { dialog: true }),
    key({ key: 'w', ctrl: true }, 'close', { panel: true, dialog: false }),
    key({ key: 'F4', ctrl: true }, 'close', { panel: true, dialog: false }),
  ]),
  entry('windows', 'guide', [key({ key: 'F1' }, 'guide')]),
  entry('windows', 'quit', [key({ key: 'q', ctrl: true }, 'quit')]),
];
