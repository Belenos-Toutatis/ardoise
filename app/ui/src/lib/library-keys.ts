/**
 * The library's keys as pure mappings (docs/questions.md Q29, point 6): what `Home`, a note's card, the card's box, the
 * search field and the « Annuler » banner answer. The components act on what these give; `lib/library-shortcuts.ts` lists
 * it for the user, and its test confronts both (`sweepShortcuts`). F1 and Ctrl + Q are `App.svelte`'s, and the keys that
 * close a dialog are `Modal`'s.
 */
import type { KeyInput } from './live-keys';
import { closeKey } from './close-keys';
import type { MoveStep } from './library-logic';
import { isPrintKey } from './print-key';

/** A key press that another handler (the card, the search field) may have taken already. */
export type LibraryKeyInput = KeyInput & { defaultPrevented?: boolean };

/** What the window of the library is like when a key reaches it. */
export interface LibraryKeyState {
  /** The editor or live mode is in front: the library stays mounted, hidden, and its keys are not its own. */
  away: boolean;
  /** A dialog is open. */
  dialog: boolean;
  /** Where the key was pressed: a text field, a list (`<select>`), a menu, nowhere (the page). */
  textField: boolean;
  list: boolean;
  menu: boolean;
  onPage: boolean;
  /** Notes are ticked. */
  selection: boolean;
  /** A side panel is open that Escape closes (not a tablet test under way). */
  panel: boolean;
}

/** `swallow`: the key is the library's and nothing comes of it (a held key, printing under a dialog). */
export type LibraryKeyCommand =
  | 'print'
  | 'clearSelection'
  | 'trash'
  | 'selectAll'
  | 'closePanel'
  | 'find'
  | 'newNote'
  | 'help'
  | 'swallow';

/**
 * The window's keys (`Home`). The selection's keys work wherever the focus is in the library (a card handles them itself
 * when it has the focus), but in a text field, whose own keys they are: Ctrl + A selects every note shown instead of the
 * window's text, Escape drops the selection (not from a list, which it closes), Delete puts it in the trash when the focus
 * is nowhere. `?`, which a French keyboard types with Shift (hence the character, not the key code), shows the list of
 * these shortcuts; not from a menu, which would stay open over it.
 */
export function libraryKey(e: LibraryKeyInput, state: LibraryKeyState): LibraryKeyCommand | null {
  // Ardoise's printing, never the web view's: taken in every case.
  if (isPrintKey(e)) return e.repeat || state.away || state.dialog ? 'swallow' : 'print';
  if (state.away) return null;
  const ctrl = !!(e.ctrlKey || e.metaKey);
  const plain = !ctrl && !e.altKey;
  const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
  if (!state.dialog && !e.defaultPrevented && !state.textField) {
    if (key === 'Escape' && plain && state.selection && !state.list) return 'clearSelection';
    if (key === 'Delete' && plain && !e.shiftKey && state.selection && state.onPage) return e.repeat ? 'swallow' : 'trash';
    if (ctrl && !e.shiftKey && !e.altKey && key === 'a') return 'selectAll';
    if (key === '?' && plain && !state.menu) return e.repeat ? 'swallow' : 'help';
  }
  if (state.panel && !state.dialog && !e.defaultPrevented && (e.key === 'Escape' || closeKey(e) === 'close')) return 'closePanel';
  if (state.dialog || !ctrl || e.shiftKey || e.altKey) return null;
  if (key === 'f') return 'find';
  return key === 'n' ? 'newNote' : null;
}

/** Alt + these keys move a card in the free order of a binder. */
export const CARD_MOVES: Readonly<Record<string, MoveStep>> = {
  ArrowLeft: 'earlier',
  ArrowRight: 'later',
  Home: 'start',
  End: 'end',
};

export type CardKeyCommand =
  | 'open'
  | 'toggle'
  | 'range'
  | 'selectAll'
  | 'clearSelection'
  | 'trash'
  | 'rename'
  | 'move'
  | 'navigate'
  | 'extend';

/** The keys of a note's card. `canReorder`: the cards shown can be moved by hand. */
export function cardKey(e: KeyInput, canReorder: boolean): CardKeyCommand | null {
  const key = e.key;
  const ctrl = !!(e.ctrlKey || e.metaKey);
  if (key === 'Enter') return e.shiftKey ? 'range' : ctrl ? 'toggle' : 'open';
  if (key === ' ') return e.shiftKey ? 'range' : 'toggle';
  if (ctrl && key.toLowerCase() === 'a') return 'selectAll';
  if (key === 'Escape') return 'clearSelection';
  if (key === 'Delete') return 'trash';
  if (key === 'F2') return 'rename';
  // The keyboard's way to reorder the free order of a binder (the drag's alternative).
  if (e.altKey && !ctrl && canReorder && key in CARD_MOVES) return 'move';
  if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End'].includes(key)) return e.shiftKey ? 'extend' : 'navigate';
  return null;
}

/**
 * The keys of a card's box, which keeps the focus once ticked with the mouse: Delete puts the ticked notes in the trash
 * (never this one alone when it is not ticked), F2 renames the note. Ctrl + A and Escape are the window's.
 */
export function boxKey(e: KeyInput, selection: boolean): 'trash' | 'rename' | 'swallow' | null {
  if (e.key === 'Delete') return !e.repeat && selection ? 'trash' : 'swallow';
  return e.key === 'F2' ? 'rename' : null;
}

/** Escape in the search field empties it; an empty one leaves the key to the window. */
export function searchClears(e: KeyInput, query: string): boolean {
  return e.key === 'Escape' && !!query;
}

/** Ctrl + Z in the library (not in a text field, nor with an editor, live mode or a dialog in front: they have their own undo). */
export function isUndoKey(e: LibraryKeyInput, state: Pick<LibraryKeyState, 'away' | 'dialog' | 'textField'>): boolean {
  if (!(e.ctrlKey || e.metaKey) || e.shiftKey || e.altKey || e.key.toLowerCase() !== 'z') return false;
  return !e.defaultPrevented && !state.away && !state.dialog && !state.textField;
}
