# Interface: library and editor (milestone M3)

Developer document (English). Requirements: SPEC §3.1–§3.4, §4.3, §4.4 (P1 items), §5, ROADMAP M3. Models:
`docs/design/notes-and-rendering.md`, `docs/file-format.md`.

## Contracts (fixed; change only with a reason in your report)

- TypeScript models of a note and of the library: `app/ui/src/lib/note.ts` (mirror of the Rust serde shapes).
- Command wrappers: `app/ui/src/lib/api.ts` (section "Library", "Editor", "Settings: tablet") and
  `onLibraryChanged(handler)` (Tauri event `library-changed`).
- Stroke geometry on screen: `app/ui/src/lib/ink.ts` (WebAssembly build of `ardoise-ink`, same outlines as the
  exports; fill with the non-zero rule). Cache outlines per stroke object; recompute only changed strokes.
- Browser stand-in: `lib/mock.ts` routes the M3 commands to `lib/mock-library.ts` (library screen) and
  `lib/mock-notes.ts` (editor), both over the demo store `lib/mock-data.ts` (mutable, `resetMockLibrary` for
  tests, `notifyLibraryChanged` after changes).
- The library screen shows the editor through `components/editor/Editor.svelte` with props
  `{ path, app, onclose, onsaved? }`.

## Rust commands (app/src-tauri)

Tauri maps camelCase arguments to snake_case parameters (`widthPx` → `width_px`). Errors are `{ code, message }`
(codes from `LibraryError::code()` / `FormatError::code()`, plus `noLibrary`), translated by `errorCodes.*`.

| Command | Arguments | Returns |
|---|---|---|
| `library_list` | – | `LibraryListing` (notes, binders, tag counts, problems) |
| `note_thumbnail` | `path`, `stamp` | PNG data URL or null. Cached in `%LOCALAPPDATA%\Ardoise\thumbnails\` (never in the library, SPEC §3.1), keyed by note id, place in the library and stamp (entries unused for 60 days are removed); from the file's `thumb.png`, else rendered |
| `create_note` | `binder`, `title` | `NoteSummary` of a new blank A4 landscape note |
| `create_binder` | `binder` | – |
| `move_notes` | `paths`, `binder` | `{ moved: [{ from, to, stamp }], failed: [{ path, error }] }` |
| `move_notes_back` | `items: [{ path, stamp, original }]` | same shape: the undo of a move, each note only if its file still has `stamp` |
| `trash_notes` | `paths` | – |
| `trash_list` / `trash_restore` / `trash_purge` / `trash_empty` | – / `id` / `id` / – | entries / path / – / count |
| `set_note_tags` / `set_note_favorite` | `path`, `tags` or `favorite`, `stamp` | new stamp |
| `retitle_note` | `path`, `title`, `stamp` | `{ path, stamp }` |
| `open_note` | `path` | `{ note, stamp }` |
| `save_note` | `path`, `note`, `stamp`, `imageKey?` | new stamp; keeps `original.bin`, audio and unknown members; writes the background image staged under `imageKey` (M7, `extras.md`); regenerates `thumb.png`; `noteConflict` if changed meanwhile |
| `render_background` | `page`, `background`, `widthPx`, `image?` | `{ url, tone }` (`PaperPicture`): PNG data URL of the paper/template/texture, with the background image `{ image, key }` (M7), and what that image makes of the ink, or null (`notes-and-rendering.md`, "What lies under the ink") |
| `tablet_info` / `forget_tablet` | – | `TabletInfo` or null / – |

The library is the one configured for this PC. A `LibraryWatcher` runs while the app is open and emits
`library-changed` (debounced) to the window; it is restarted when the library changes.

## Screens

- **Main window** (`Home.svelte`): sidebar (all notes, favourites, binders as a tree, tags, trash; tablet entry
  that opens the tablet test) + top bar (search, sort, new note, settings) + content (note grid, trash view, or the
  editor full-space when a note is open).
- **Grid**: thumbnails, title (date when untitled), date; sort by date or title, ascending/descending; search by title
  and tags (accent- and case-insensitive); click opens, Ctrl/Shift-click selects; selection actions: move to binder,
  tags, favourite, trash; drag notes onto a binder in the sidebar; conflict copies flagged; refresh on
  `library-changed`.
- **Trash**: restore, delete for good, empty (with confirmation).
- **Editor**: toolbar (tools: select (a rectangle, then a lasso at the next click on its button or `V`: `SelectWay`, docs/questions.md Q22), pen, eraser whole/partial, pan; ink tool, colour (Inkspace palette +
  remembered custom colours), width; paper, template, texture; rotate ¼ turn; crop auto/manual; undo/redo; save), a
  side panel whose last block is the layers zone (`LayersZone.svelte`, shared with live mode: a click on a row chooses
  the layer that the pen, the eraser and the selection act on; eye, pencil, up/down/merge on the chosen row, « Add a
  layer »; M14) and the page drawn as SVG over the rendered background (`render_background`), zoom with the wheel at the
  cursor, pan by dragging with the middle button or Space; keyboard: Ctrl+Z, Ctrl+Y / Ctrl+Shift+Z, Ctrl+S, Del,
  Ctrl+C/Ctrl+V, Esc. Style applies to the selection, or to the whole note when nothing is selected. Undo/redo is
  unlimited during the session. Leaving with unsaved changes asks for confirmation.
- **Settings**: language, theme, library (existing), tablet (registered tablet, forget it, open the tablet test).

All visible text goes through `locales/fr.json` and `locales/en.json` (parity test).

## M8: sheet format, image turn, clipboard (agent `page`)

All in the editor's Page panel (`PagePanel.svelte`, `BackgroundImageSection.svelte`) and `lib/editor/` (pure operations,
unit-tested in `page-format.test.ts`; component tests in `Editor.page.test.ts` and `BackgroundImage.test.ts`). The note
format does not change; every change is one undoable step.

- **Portrait / landscape** (`ops.setOrientation`) swaps the page's width and height and does *not* turn the ink: the
  strokes and the background image keep their orientation. "Turn the sheet with the writing" (`rotateQuarter`) stays,
  under its own heading; the panel's texts spell out the difference. A page is landscape when wider than tall (a square
  one counts as portrait).
- **Paper size** (`ops.resizePage`): presets A4 210 × 297, A5 148 × 210, Letter 215.9 × 279.4 and "Tablet" 216 × 297 mm
  (the Bamboo Slate page, which is not a true A4: 29700 × 21600 units), always in the page's current orientation
  (`lib/editor/page-size.ts`), plus two millimetre fields (10 to 2000 mm a side) and an Apply button. The select shows
  "Custom" when the size is none of the presets.
- **What happens to the ink** (decided here): by default the ink keeps its size and place. When some of it would fall
  outside the new page but all of it fits (bounds of the samples, hidden layers included), it is moved back inside by
  the smallest shift; when it does not fit it is left where it is, and a notice says how many strokes now lie beyond the
  page. Such strokes are kept in the note (they are not drawn; the former size brings them back; the crop does not
  delete hidden ones). With "Scale the writing with the sheet", the whole old page is scaled uniformly to fit the new
  one and centred in it: strokes, stroke widths and image alike (no distortion; times and pressures untouched).
- **Background image** follows the ink in both cases (same shift, or same scale and shift), so that annotations stay
  aligned with it; the "Placement" select then shows "custom" and the user can re-fit it.
- **Turn the image alone** (`turnImageAlone`): the stored pixels' `quarterTurns` change and the image is placed again
  with the fit it had (contain, cover or stretch; contain when its proportions made them all the same, so that it is
  never distorted); an image moved or cropped by hand turns in place around its centre. Page and strokes stay.
- **Orientation of notes made from a file**: `create_notes_from_file` already gave a PDF page its own size and an
  image an A4 sheet of its orientation (`page_for_pdf`, `page_for_image`; the PDF page size has its `/Rotate`
  applied by Windows), the library dialog now says so. When an image or PDF page is put under an *existing* note
  and its orientation differs (never for a square image), the section asks whether to switch the note to that
  orientation: the switch and the placement are one undo step, the image fitted on the switched page.
- **Clipboard** (`lib/editor/clipboard.ts`): strokes travel as JSON text with a marker
  (`{"ardoise":"ardoise-strokes","version":1,"strokes":[{tool,color,width,points}]}`) on the system clipboard, so a
  paste works in another note, window or session; anything else is ignored (the paste event is left alone), and
  decoding validates every field and bounds the size and the ranges (what a saved note could not hold is refused, never pasted: `t` an integer in `0..=u32::MAX` with at most 24 h between samples, `x`/`y` within ± `MAX_PAGE_SIDE`, width in `(0, 100 000]`; a pressure outside 0..1 is clamped). Ctrl+C / Ctrl+X / Ctrl+V use the browser's copy / cut / paste
  events (no permission prompt in WebView2); the selection panel's Copy / Cut / Paste buttons use
  `navigator.clipboard`. Pasted strokes keep colour, tool, width, pressure and points, land on the active layer, are
  selected, and are offset by 4 mm diagonally (repeatedly) while an identical copy already lies at the place; strokes
  that would be wholly outside the page are centred on it. **Timing:** the pasted samples are re-timed to start 0.5 s
  after the last sample of the destination note, keeping their own rhythm, so the replay draws them last, as written
  (Duplicate keeps its old behaviour).

## Tests

- Component tests (vitest + jsdom) for each screen, with the browser stand-in.
- Pure editor logic (`lib/editor/*.ts`: operations, undo/redo, lasso and eraser hit tests, rotation, crop) unit-tested.
- End-to-end (`cargo xtask e2e`): the real release executable on a demo library, driven through WebView2's DevTools
  protocol: open a note, modify it, undo, save, find it by search — in French and in English.

## M8: pen and touch

Feedback from a Surface with its pen and touch screen. Pure logic in `lib/gestures.ts` (tested without the DOM);
the components only feed it Pointer Events fields and apply what it returns.

**Classification** (`pointerKind`): `pointerType: 'touch'` is a finger; `'pen'` is a pen tip, or the **eraser end**
when `buttons & 32` (or `button === 5`); anything else is a mouse (its behaviour does not change).

**Pen** (editor, `Canvas.svelte`):

- The eraser end erases with the current eraser settings (whole stroke or partial, radius) whatever the selected tool,
  and shows the eraser circle while it hovers (`pointermove` with `buttons & 32`). It does nothing in a replay
  (`readonly` prop) or while the split panel is open. *Not verified on hardware*: whether WebView2 reports
  `buttons & 32` for a hovering inverted pen as well as for contact (`docs/hardware-tests.md`, H3).
- The stroke width follows the pen's pressure (it already did: the editor records `pointer.pressure`, the geometry
  maps it to the diameter). A mouse keeps its constant 0.5, a finger a constant 0.6 (`inkPressure`), a pen reporting
  0 counts as 0.6.
- **Barrel button** (`buttons & 2` on a pen): a **temporary lasso**, whatever the tool and whatever the way of the Select
  tool (rectangle or lasso, below); the selection it makes is the one the Select tool would make (Shift adds, Ctrl
  removes), and the tool does not change. A mouse's right button is
  not the barrel. Pressing the barrel button of a pen that is not drawing may arrive as a `pointermove` whose `buttons`
  changed, with no `pointerdown` (this is what WebView2 does with the DevTools protocol): it starts the lasso too, and
  releasing the button ends it. One press of the button makes one lasso: once it was dropped by Escape, or ended by
  lifting the pen before the button, the moves that follow with the button still held start no other. The DevTools protocol cannot send the eraser button (it drops bit 32), so the eraser
  end is checked by unit tests and by hand only. The canvas shows no context menu for a pen (Windows turns the barrel button into a right click).
- **Palm rejection** (`PenPresence`): while a pen is in contact or has been seen hovering less than 1.2 s ago (or until
  `pointerleave`), touch is ignored on the page; a pen arriving (touching or hovering) drops the fingers being tracked and what one had
  begun (a grab of the selection, a stroke with "Draw with a finger"), nothing of it kept.

**Touch** (`TouchGestures`): by default a finger never draws.

- One finger pans (after an 8 px slop that is not lost as a jump), two fingers pinch (zoom around their centre and
  pan together, `pinchView`), a double tap (two quick still taps within 40 px) fits the page (the double click the
  browser makes of it opens nothing). With the text, equation and bookmark tools a finger's tap puts one down, unless a
  second finger joined or the pen came.
- **Draw with a finger** (`touchPrefs.drawWithFinger`, `lib/touch-prefs.svelte.ts`): a finger then acts like the
  mouse with the current tool (drawing, lasso, crop…); the two-finger pinch still works, and a second finger
  dropping while the first one draws **drops the stroke without reporting it**. It is an interface preference kept in
  the browser storage (`ardoise.touch.drawWithFinger`, like the custom colours and the export choices), not a
  setting of `ardoise.toml`: it describes the screen of one PC. Switch: Settings > Pen and touch, and a "Finger"
  toggle in the editor's zoom bar. With the Pan tool, or in a replay, a finger always pans.
- The same gestures apply to the replay viewer (the editor's canvas in `readonly` mode), to the live control window's
  preview (`LiveCanvas` `preview`: one finger moves the projected area as the mouse does, two fingers pinch it, a
  double tap shows the whole page) and to the presentation window (see `tablet-live-classroom.md`).

**Fit the width** (`fitWidthView` in `lib/editor/view.ts`, `lib/live-view.ts`): next to every "fit the page":
editor and replay "Width" button in the zoom bar and **Ctrl+2** (matched by key code, so French keyboards work), live
mode "Width" button and the **W** key (listed in the keyboard help), presentation window the **W** key. A page taller
than the window shows its top.

## M10: About and distribution

**The « À propos » screen** (SPEC §9). Settings > *À propos* (`AboutSection.svelte`) shows "Ardoise, version X" and
one line on the licence, with a button that opens `AboutDialog.svelte` in the shared `Modal` (Escape closes it, Tab
stays inside, the focus goes back to the button). It replaces the old version line of Settings. It is not repeated in
the library header, which only holds the Settings button.

- **Content**: name and version; the licence GPL-3.0-or-later with one plain sentence (use, study, change, share; a
  distributed modified version stays free; no warranty) and the full `LICENSE` behind a disclosure button; the credit
  to Tuhi (same wording as `THIRD-PARTY-NOTICES`: its documentation of the protocol guided Ardoise, which
  reimplements it and contains no Tuhi code); Cisco's notice as `OpenH264State.notice` sends it (fallback: the same
  sentence from the locale), the sentence saying that the user downloads OpenH264 from Cisco and that it is never
  shipped, and whether it is installed here; the components (name, version, licence) with a filter field that
  matches every word against name, version and licence (`lib/about.ts`, accents and case ignored) and a "shown of
  total" counter; the full notices behind a second disclosure button.
- **Data**: the exe embeds the repository's own `LICENSE` and `THIRD-PARTY-NOTICES` with `include_str!`
  (`app/src-tauri/src/about.rs`); the component list is parsed back from the notices' two package lists, so the
  screen and the file cannot disagree (a test checks the counts announced by the headings). Two commands:
  `about_info` (version, SPDX licence, components) and `about_text("license" | "notices")` (long texts, fetched only
  when the user asks and kept; an unknown name is a `{ code: "unexpected", message }` error). The notices add about
  0.8 MB to the exe, so they are not compressed.
- **Accessibility and themes**: disclosure buttons with `aria-expanded` and `aria-controls`; the scrollable list and
  texts are focusable (`tabindex="0"`, labelled) so the keyboard can scroll them; the table has column and row
  headers; colours come from the theme variables only, so dark mode follows.
- **Tests**: `AboutDialog.test.ts` (both languages, filter, disclosures, errors), `lib/about.test.ts`, the Rust tests
  of `about.rs`, and the journey `app/e2e/journeys-m10-about.mjs` (`aboutJourneys`, not wired into `run.mjs`).

**`THIRD-PARTY-NOTICES` is complete** (`xtask/src/licenses.rs`): a package that ships no licence text (or only a
NOTICE file) gets the standard text of each licence of its expression, from `xtask/licenses/` (Apache-2.0, MPL-2.0,
and MIT, BSD-2-Clause, BSD-3-Clause templates with a `{holders}` placeholder). The holders on the "Copyright (c)"
line are the manifest authors (names only, e-mail addresses dropped), otherwise "the <repository> contributors" with
the repository address; with neither, the generation fails. Texts identical to one already in the file are merged
into its "Covers" list (Apache-2.0 and MPL-2.0 were), the others are new texts. The file also has a section on the
Cisco OpenH264 binary, which is not shipped. The automatic check (`cargo xtask licenses`, part of `check`) already
covered every package of the resolved Cargo graph (all platforms, dev and build dependencies) and of
`package-lock.json`, a superset of what ends up in the exe, so no gap was found there.

**`cargo xtask dist [--reuse]`** (`xtask/src/dist.rs`): checks the licences, builds the release exe like `check` does
(`--features custom-protocol`; `--reuse` takes `target/release/ardoise.exe` as it is), refuses an exe of 30 MB or
more, and writes `target/dist/ardoise-<version>-windows-x64.zip` (version of `[workspace.package]`) with, under
`ardoise-<version>/`: `ardoise.exe`, `LICENSE`, `THIRD-PARTY-NOTICES`, `LISEZMOI.txt` (French then English, CRLF)
and `guide/*.html`. Each `docs/guide/*.md` becomes a standalone page with `pulldown-cmark` (tables and
strikethrough; links to another guide page rewritten from `.md` to `.html`, fragment kept; a link to a file outside
the guide is left as is and reported as a warning; headings get GitHub-style anchors; one embedded stylesheet,
light and dark, with a print version). The archive is deterministic (entries sorted, fixed timestamps and
permissions, same bytes for the same inputs); the size and SHA-256 are printed. Nothing is uploaded or published.
Tests build an archive from a fake exe and a throwaway guide.

## M10: review fixes (interface)

- **The library stays mounted.** `Home.svelte` keeps the library shell in the DOM (class `shell-hidden`, `display: none`) while the editor or live mode shows over it. A tablet test in progress, the registration wizard, the OpenH264 download, an unsaved Settings draft, the binders opened in the sidebar and the 1,000 cards all survive. `leaveLibrary` notes the scroll position and the card that was opened; `backToLibrary` gives both back. The assistant's `open_note` no longer closes the open panel.
- **Shortcuts** of the library (Ctrl+N, Ctrl+F) are ignored under the editor, live mode and any library dialog; `createdFromFile` ignores a late answer when the dialog is no longer the current one.
- **Editor.** `blocker()` (for the assistant) also refuses during an export, print or video dialog, the split panel and the leave question, and counts a title typed but not renamed as unsaved. The leave question is a `Modal` (`role="alertdialog"`: Tab stays inside, focus returns to the button). A path that changes from outside while the note has unsaved edits asks first (`switching`); a failed rename keeps the editor open with its error. A background image that cannot be loaded says so.
- **Modal.** Escape is heard on `window` by the topmost modal only, wherever the focus is; the card takes the focus back when its focused control becomes disabled (`MutationObserver`).
- **Live mode.** Space is always « next page » (buttons do not keep it; `keyup` is cancelled too so that a focused button is not clicked); Esc closes the projection when open, otherwise asks (a `Modal`, « Continuer » focused); « Clear the page » offers « Annuler l'effacement » for 8 s (the clearing is a step of the page's history in Rust: command `live_restore_cleared`, only while that page is on screen; the ink kept turns with the page); « Fermer quand même » stops the projection and the session; « Terminer » waits for `live_start`. M14: the toolbar's style group is the tablet's (« Tablette ») and the « Ordinateur » group holds Select, Pen (P), the computer's ink and Undo/Redo; the layers zone is the first block of the side panel and replaces the « Nouveau calque » button (`tablet-live-classroom.md`, "M14").
- **Errors.** `genericError()` (api.ts) composes « Une erreur est survenue. » with the coded phrase made a sentence; `saveFailed` events carry the library error's `code`.
- **Long PDF.** `cancel_create_notes` sets a flag that `notes_from_file_cancellable` checks before and after each rendered page; the notes already made are removed and the call fails with the code `cancelled`. The dialog shows a progress bar and a « Cancel » button while notes are made.
- **Selection with the pen or a finger.** After a lasso made with the pen's barrel button (the tool is still the pen), the tip and a finger move and resize the selection instead of drawing (`barrelPicked` in `Canvas.svelte`; handles are shown); with the selection tool, a finger that would navigate takes hold of the selection when pressed on a handle or inside the frame. The rules of the grab are those of the live control window (`lib/selection-grab.ts`): a press that goes less than `CLICK_PX` changes nothing (a tap that trembles), nor does a selection brought back to its place, and a resize stops at 20 times the size. A `lostpointercapture` coming from a child (implicit capture of a finger pressed on ink) no longer cancels the gesture.
- **The selection tool's two ways** (docs/questions.md Q22). The way (`SelectWay`: `'rectangle'` or `'lasso'`, `nextSelectWay` in `lib/editor/state.ts`) is one preference of the computer for the editor and for live mode, `selectPrefs` (`lib/select-prefs.svelte.ts`): the rectangle the very first time, then the way used last, kept in the browser storage (`ardoise.select.way`, like « Draw with a finger »: it survives a restart and is never in a note) and followed across windows by the `storage` event. It is not part of the `Doc`, of `ToolSettings` or of the history. `Editor.chooseMode` (the toolbar's button and the V key, one turn per press: a held key does not go round) calls `selectPrefs.turn()` when the tool is already the select tool; any other way of choosing the tool just selects it, in the way remembered, and the toolbar's button shows that way meanwhile (what a click will give). In `Canvas` the rectangle is the same `lasso` drag with `box` set (its `points` are the two corners): it is drawn as `rect.lasso.marquee` (the lasso's dashed look, the danger colour with Ctrl) and ends by asking `selectInLasso` and `objectsInLasso` about the rectangle's four corners, so both ways take the same strokes (half of their samples inside) and the same objects (box centre inside) for the same area; a click and the Shift/Ctrl/frame rules are the lasso's. The pen's barrel button always starts the free lasso (`startBarrelLasso`). Nothing of it reaches the projection, the replay (its tool is the pan) or the exports. The button's visible label stays « Sélection » / « Select » (the longer name made it wrap and grow taller at some widths); its title and accessible name say the way (`editor.modes.selectRectangle`, `selectLasso`), its drawn icon (`data-way`) shows it, and the help line (`editor.selectHelpRectangle`, `selectHelpLasso`) says it and how to turn it. The tool buttons' row stretches them to the tallest, so the way never changes a height. Live mode: see "Live: the same two ways" in docs/design/tablet-live-classroom.md.

## M10: library features

Requirements: SPEC §3.4, §4.3 (tag colours, multiple selection), §5 (feedback for long operations, undo). The note
format stays 1.2.

| Command (`organize.rs` unless said) | Arguments | Returns |
|---|---|---|
| `rename_binder` | `binder`, `name` | the new binder path; `binderExists` rather than replacing a folder or file, `binderNotFound` |
| `delete_binder` | `binder` | `BinderDeleted { trashed: TrashEntry[], failed: { path, error: {code, message} }[], kept: string[] }` |
| `tag_colors` / `set_tag_color` | – / `tag`, `color \| null` | `{ [tag in lower case]: colour id }`; `invalidTagColor`, `tagColorsNewer`, `tagColorsConflict` |
| `trash_notes` (`library.rs`, body in `organize.rs`) | `paths` | now `{ trashed: { path, id }[], failed: { path, error }[] }`: every note that can go is trashed, the trash ids serve « Annuler » |
| `inspect_library` (`commands.rs`) | `path` | `{ existing, notes, complete }`: notes counted by a bounded walk (`count_notes`, 20 000 entries) |

- **Turning several notes** (« Tourner à gauche » / « Tourner à droite » in a card's menu, `lib/library-batch.ts`, `lib/library-activity.svelte.ts`):
  each note is opened (`open_note`), turned by the editor's own `ops.rotateQuarter` and saved (`save_note`, with the
  stamp read; no image key, so the note's background member is kept), one after the other. One implementation for the
  editor and the library: they cannot disagree. Progress with « Arrêter » (stops between two notes), failures listed
  per note with the translated `errorCodes.*` phrase, then the undo notice; undoing turns each note back the other way
  only if its stamp is still the one the turn returned (a note changed since is listed, not touched). Turning back is
  exact up to the rounding of `h − (h − y)` on f32 samples (a fraction of a micrometre). As in the editor, the first
  save that changes the ink keeps the version before it (`original.ardoise`, « Revenir à l'original ») and `modified`
  changes, also when the turn is undone. Operations on several notes run one at a time: one asked meanwhile (an undo)
  waits for the running one. A note opened in the editor while a turn runs is not skipped: the stamp check keeps
  either version from being overwritten silently (the editor reports the conflict).
- **Undo notice** (`ActivityBanner.svelte`): after a turn, « Mettre à la corbeille » (button or Delete) and a binder
  deletion; 8 s each, paused while the pointer or the focus is on them; up to three stay on display (a notice never
  silently takes the place of another). **Ctrl+Z** in the library undoes the latest one (not in a text field, not
  while an editor is open), so that the keyboard need not reach it in time (WCAG 2.2.1). It sits at the bottom of the
  library's scrolling area, after the content (sticky), so it never pushes the cards under the pointer; the progress
  and the failures appear there too. The library's own error and notice stick to the top of that area
  (`.library-banners`): in view wherever the grid is scrolled. `trash_notes` trashes every note it can and returns the failures; the notes that
  stayed stay selected.
- **Tag colours**: `_ardoise/tags.json` (format in `docs/file-format.md` §6), loaded by the sidebar
  (`lib/tag-colors.svelte.ts`) and on every `library-changed`. Eight palette ids (`lib/tag-colors.ts`); `tag-colors.css`
  gives each a dot, a chip background and a chip text colour for the light and the dark theme (text contrast 6.2:1 at
  least). Shown on the cards' chips, the sidebar's tags and the tags panel; chosen with `TagColorPicker` (sidebar row,
  tags panel), a menu of `menuitemradio` (arrow keys, one Tab stop on the current colour). The watcher only reports
  notes, binders and orders: the colours are read again at every change of the library, when the window comes back to the front, and every
  minute (a colour changed on another PC arrives through Nextcloud in `tags.json`).
- **Binders**: menu « ⋯ » on each binder row (`BinderEditor.svelte`). Rename: the folder is renamed in place
  (`rename_no_replace`; a change of case only works on Windows), the view and the open branches follow. Delete:
  confirmation with the count of notes (the sidebar's count, sub-binders included) and of sub-binders, « Annuler »
  focused first; the notes go to the trash one by one (`Library::trash`, so each is restorable to its own binder),
  then the folders left empty are removed deepest first (`remove_dir` only: other files, hidden files and links keep
  their folder, and the notice names the deepest folders that could not be removed: they still hold files, or are in
  use). « Annuler » recreates the binder and restores its notes (empty sub-binders are not recreated). The focus goes
  back to the binder (renamed or not) or to « Toutes les notes » after a deletion.
- **Settings › change library** (`LibrarySetting.svelte`): the chosen folder is inspected and shown with
  `LibraryFolderFacts` (also in the wizard): existing library or new, number of notes (or « at least » when the count
  stopped); « Utiliser ce dossier » switches, « Annuler » does nothing; the current library picked again changes nothing.
- **Plurals**: `tn(key, count, params)` picks the `one` or `other` form of a catalog entry `{ "one": …, "other": … }`
  with `Intl.PluralRules` (French: 0 and 1 are `one`); `{count}` is optional in a form. The tests check that every
  plural message has exactly these two forms in both languages.

## M10: performance

`cargo xtask perf` (`xtask/src/perf.rs`, `app/e2e/perf.mjs`, method and last table in `docs/performance.md`) measures the SPEC §8
targets on `target/release/ardoise.exe`. Decisions:

- **Split.** The Node script drives the app (a portable copy per run, fresh `LOCALAPPDATA`, DevTools port, same pattern
  as `run.mjs`) and returns raw numbers (times, one frame interval per frame); Rust computes the statistics (mean fps,
  p95, frames over 25 / 50 ms), judges them and prints the table, so that the pure parts are unit-tested.
- **Ready mark.** The interface sets the User Timing mark `ardoise:library-listed` (`lib/perf.ts`, from `NoteGrid`) two
  animation frames after the grid has cards, and each thumbnail `img` gets `data-drawn-at` (`performance.now()`) on
  `load`. Start = spawn (wall clock) to `timeOrigin + mark.startTime`; no behaviour changes.
- **Large library.** `--create-demo-library DIR --demo-notes N` (`app/src-tauri/src/demo/bulk.rs`): the 8 demo notes, then
  copies of them with unique ids (from `…-000000001000`), titles, dates over 18 months, tags and 24 binders. The default
  demo (8 notes) is unchanged.
- **Live mode** runs the simulated tablet (`--simulated-tablet`: 5 ms samples, a 600 s handwriting script) through the
  registration wizard and the sync, then opens live mode, as the end-to-end journey does. Frame intervals come from a
  `requestAnimationFrame` loop in the live window, with WebView2 started with `--disable-features=CalculateNativeWinOcclusion`,
  `--disable-backgrounding-occluded-windows` and `--disable-renderer-backgrounding` so that a window hidden behind another
  is not throttled.
- **Export** is the release benchmark `export_speed_mp4_2min` of `ardoise-media` (Media Foundation back end forced), run by
  `cargo test --release`; it prints a `PERF-EXPORT` line the task parses.
- The numbers depend on the PC and its load: the table records the CPU, cores, RAM, GPU and Windows version.

## M10: drafts and session end (agent `m10-fix-hard`)

Review finding: the editor kept edits in memory until Ctrl+S, and Windows ending the session lost them silently.
Checked in tao 0.37.2 (`platform_impl/windows/event_loop.rs`, `thread_event_target_callback`): `WM_QUERYENDSESSION`
is not handled (Windows is told yes), and `WM_ENDSESSION` ends the process at once (`std::process::exit(0)`); no
`CloseRequested` reaches the interface, so the leave dialog never shows at shutdown, logoff or a Windows Update restart.

- **Drafts** (`app/src-tauri/src/drafts.rs`, `lib/editor/drafts.ts`): while the note is dirty, the editor hands its
  present state to `draft_write` 2 s after the last change, and no later than 10 s after the first unwritten one
  (`DraftKeeper`). One JSON file per note in `%LOCALAPPDATA%\Ardoise\drafts\<copy>\` (temp folder when unset), the copy
  being `pipe::settings_hash` of the settings location as for the bridge pipe: `draft-<FNV-1a of library + note id>.json`
  holding the note as edited, the library, the file's path and id, the stamp the edits started from, the time and the
  process token (`session`). A background image staged in memory only (imported, not saved) is written beside it once
  per staging key. Every write is atomic (`fsutil::write_atomic`); nothing goes into the library, so drafts never sync.
  The key is the id **of the file** (`noteId`, from `open_note`, or the copy's after "save as a copy"): the edited note
  keeps the old id after a copy.
- **Removed** when the note is no longer dirty (saved, or undone back to the saved version) if this editor wrote it, on
  "leave without saving", on "Discard" in the recovery dialog (asked twice), or once restored as a copy. Never by age.
- **Offered** when the note is opened (`draft_find` by the file's id): `recoveryOf` compares the draft's base stamp with
  the file's: equal → "Recover the changes" puts the draft's note over the opened one as **one undoable step** (Ctrl+Z
  gives the saved version back; the note is then dirty and saved as usual); different (another PC saved it through
  Nextcloud) or unknown → only "Recover into a new note" (`draft_restore_copy`: a new note "<title> (récupérée)" in the
  same binder, else the root, new id, the draft's image; the newer note is not touched), which the editor then opens.
  A draft holding exactly what the file holds (a save whose draft could not be removed) is removed quietly.
  `RecoveryDialog.svelte` is modal; "Later" goes back to the library and keeps the draft. While it is open, the
  keeper holds its writes (`hold`) and the editing keys are off, so nothing written now replaces the earlier draft.
- **On the library screen** (`DraftsBanner.svelte`, one line in `Home.svelte`): `draft_list` gives the drafts of the
  current library written by an earlier run (another `session` token), most recent first: "Open" (the note found by
  path, else by id) or, when the note is gone, "Recover into a new note"; "Discard" asks once more. Reloaded when the
  library listing changes.
- **Session end** (`app/src-tauri/src/session_end.rs`): the editor reports dirtiness through `set_unsaved_work(reason)`
  (the sentence `drafts.shutdownReason`, in the interface language); while set, the main window has a
  `ShutdownBlockReasonCreate` reason (destroyed when nothing is unsaved). The main window is subclassed
  (`SetWindowSubclass`, installed in Tauri's setup on the window's thread): on `WM_QUERYENDSESSION` it emits
  `session-ending` (from another thread, after the procedure returns), on which the editor writes its draft at once,
  and answers FALSE while work is unsaved unless `ENDSESSION_CRITICAL` (Windows then shows "Ardoise is preventing
  shutdown" with the reason; "Shut down anyway" sends `WM_ENDSESSION`, which tao turns into `exit(0)`, the draft
  being on disk by then). A forced end (`EWX_FORCE`, critical) or a crash keeps the last periodic draft. Live mode and a recording
  of the microphone count as unsaved work too; live mode is closed on `WM_ENDSESSION` (M12: `tablet-live-classroom.md`, "Session end").

## M10: one window per copy (agent `m10-fix-hard`)

`app/src-tauri/src/instance.rs`. Rather than `tauri-plugin-single-instance` (MIT/Apache, but keyed by the
configuration's identifier, so one per PC and not per copy, and a second instance that does not find the first one's
window carries on as a second app), a named mutex and a window class:

- The windowed launches (`guarded`: no argument, `--diagnostic`, `--simulated-tablet`) claim
  `Local\ardoise-instance-<user SID>-<copy hash>` (`CreateMutexW`, owned by the main thread for the life of the
  process); the copy hash is the bridge pipe's `settings_hash(settings_key(SettingsStore::copy()))`, the place of the
  `ardoise.toml` next to the executable whether or not it is the file in use, so two folders run side by side, and a copy
  keeps its names while its settings go to `%APPDATA%` and come back (unwritable folder).
  `--mcp [--read-only]`, `--self-test`, `--create-demo-library`, `--import-inkspace` and `--diagnostic --simulated`
  never claim it.
- The main window's class is `Ardoise-<copy hash>` (`window_classname`). A second launch whose mutex already exists
  looks for that window every 100 ms (`FindWindowW`) and brings it to the front (`ShowWindow` restore,
  `SetForegroundWindow`: the new process was started by the user and may give the focus away), then exits with 0. If
  the mutex is released meanwhile (the first app is closing, or crashed: the mutex is abandoned), it becomes the app;
  after 20 s without a window it exits quietly (the first one is still starting). A second `--diagnostic` launch only
  shows the open window (the tablet test is one click away there).
- Without a settings location or a SID (non-Windows builds), no guard.

Checked on the development PC (Windows 11, a debug build with the interface embedded; window messages sent with
`SendMessageTimeout` as Windows does at logoff): before the fix (the exe of main f3841d4), a dirty note let
`WM_QUERYENDSESSION` through (answer 1, no reason) and `WM_ENDSESSION` ended the process with 0, the change lost after a
restart. After it: a clean note answers 1; a dirty one answers 0, `ShutdownBlockReasonQuery` returns the French reason,
the draft holds the latest change 166 ms after the query (the periodic write would come 2 s later), `WM_ENDSESSION`
ends the process with 0, and the restarted app lists the draft and offers it ("restore"). A process killed 2 s after an
edit (`taskkill /F /T`) leaves its draft, offered and restored after the restart, and removed once saved. A second
launch of a copy exits with 0 within 0.3 s and restores and brings forward the minimised first window; `--mcp
--read-only`, `--create-demo-library` and `--self-test` of that copy work while it is open; a copy in another folder
runs beside it; two launches at the same moment leave one app. Journeys: `app/e2e/journeys-m10-fix-hard.mjs`. Not
checked: a real shutdown or logoff (Windows' own "apps preventing shutdown" screen).

## M10: the library with a thousand notes

- Watching: Windows ends a watch without a word when the folder watched goes (a network drive, a folder renamed or made
  again by a synchronisation). `watcher.rs` looks every 5 s whether the folder at the library's path is still the one
  watched (two questions about the folder itself, nothing is listed), starts the watch again when it is not, and tells the interface that the
  library changed. A library that is not there yet is waited for the same way. A file system that never answers about an
  open folder (WebDAV, virtual drives) is only asked about the path.
- Listing: `Library::list_with(&mut HeaderCache)` reuses the header of every note whose file kept its stamp (the app
  keeps one cache, `library::HEADERS`; `listed_note_id` gives the thumbnails the id without opening the note), and the
  walk takes each note's stamp from the directory entry (no extra open on Windows). `Listing.binders` comes from the
  same walk. The watcher's first scan runs on its thread (`LibraryWatcher::wait_until_scanned`), so the window and
  `set_library` never wait for it; the commands that touch the library run through `notes::blocking`.
- Thumbnails: a store no longer lists the cache folder; the folder is read once per run (`scan_cache`) and the name last
  written for each note file is remembered.
- Grid: one shared `IntersectionObserver` (`lib/near-viewport.ts`), a card menu listens to the page only while open,
  selection lookups use a `Set`, the thumbnail cache is sized for the library (400 to 2000 pictures, 64 million
  characters at most).
- Unreadable files: each problem carries its error `code` (`errorCodes.*`, like the library errors) and shows in a
  banner above the grid.

## M15: the setting of "Straighten shapes" (package C)

- **Values**: `AppState.shapes` (`ShapeSettings`, `[shapes]` of `ardoise.toml`), changed through `api.setShapes`. `lib/shape-settings.ts` holds the defaults (the thresholds of before M15), the limits and `toShapeTuning` (an unticked alignment box becomes a `null` limit). The editor keeps the values it changed in `chosenShapes` and falls back to `app.shapes` (brought within the limits, as Rust does); each change goes to `ShapesSaver` (about 300 ms after the last one, at once when the panel closes, the editor goes away or Windows ends the session; a window close, whatever starts it, is held back by `holdClose` while `ShapesSaver.busy`, then `closeWindow` flushes and destroys the window), whose answer is passed to `onchange` so that the next editor starts from the saved values. A failed write shows a notice, the values stay on the page and stay pending, so the next flush (panel closed, window closed, editor gone) tries once more; there is no retry loop.
- **Toolbar**: the straighten button is a split button (`.split`): the main part straightens, the small one (`data-action="straighten-settings"`, `aria-expanded`, `aria-controls`) opens `StraightenPanel`, a non-modal `role="dialog"` hanging under it. Escape (handled first in the editor's keydown) closes it and gives the focus back to the small button; a `pointerdown` outside the button and the panel (capture listener, only while open) closes it; leaving the selection tool, splitting or replaying closes it too. Straightening by any route (button, F, side panel, « Redresser ») closes it.
- **Preview**: while the panel is open, `Editor` computes `previewStraightening(doc, ink, toShapeTuning(shapes))` (at once on opening, then at most once per animation frame through `nextFrame` when a value or the selection changes); the count line is its `groups.length`. `Canvas` takes it as `straighten`: the replaced strokes (`sources`) get `.straighten-faded` (opacity 0.3, like the split preview's kept part) and the new strokes are drawn as a dashed accent centre line (`g.straighten-preview`, `vector-effect: non-scaling-stroke`), not while a selection is being moved. Nothing of it is in the note; applying recomputes with the same values (the recognition is deterministic), so it applies what the preview showed.
- **Fit**: `StraightenPanel.fit()` (on mount, on window resize, and when the toolbar's size changes) sets `--room` (the window's height less the button's bottom, a 6 px gap and a 12 px margin, never under 160 px: on a window lower than the app's 560 px minimum height, with very little room under the button, the panel would pass the bottom of the window) and `--shift` (moves it left when the button is so far right that the panel would leave the window). The CSS does the rest: `max-height: var(--room)`, `overflow-y: auto`, `overscroll-behavior: contain` (a wheel turn does not zoom the page behind), `width: min(360px, 100vw - 24px)`, and the button row `position: sticky; bottom: 0` with the panel's background. The warning uses the new `--warn` and `--warn-bg` tokens (light and dark).
- **Tests**: `Editor.shapes.test.ts` stubs `Ink.straighten` with a recognition that follows `minSizeMm`; the real one is tested in Rust and `ink.test.ts`. Journey: `app/e2e/journeys-m15-straighten.mjs` (it needs the WebAssembly to follow the tuning).

## M16: the tabbed side panel

The editor's side panel and the live control window's are one rail of tabs (Layers, Page, Background, Sound, Projection, Help) with its badges, its block above the open tab and its list of shortcuts: see `docs/design/side-panel.md`.

## M17: live paper and background, editor projection, sound while writing

Live's Page and Fond tabs, the editor's Projection tab (projector, projected area, share) and the Son tab's « Pendant que j'écris » mode are described in `docs/design/paper-projection-narration.md`.

## Escape in the editor, in steps

SPEC §4.4 « Échap dans l'éditeur » (Q20; the last step changed on 2026-11-14, Q21). `lib/editor/escape.ts` is the order, pure (`escapeStep`); `Editor.svelte` (`onescape`) gathers the state and does what the step says. One press does one step, a key held down (`repeat`) none after the first, and `Ctrl`, `Alt` or `Meta` + Esc is not this (`Shift` + Esc is). The steps, the smallest first:

1. **The unsaved-changes question** is open: « Rester » (`stay`), as before.
2. **A dialog** the editor does not own (`modalOpen()`, the export, print, video and share dialogs, the revision dialogs, the draft offer) answers Esc itself: the editor does nothing.
3. **A gesture under way** (`Canvas.dragging()`): `Canvas.cancelGesture()` drops it without touching the note (a stroke, a shape, a lasso, an erasing, a move or resize, a crop or zone rectangle; a pan stays where it is). Esc used to be swallowed here, so as not to change the document under the gesture. Then **the typing of a text frame or a bookmark** ends (`endText`, `endBookmark`), and **an equation being written** (`endEquation`). The « Caractères » tab of the side panel (the Greek letters of the Text tool) is a tab, not a pop-up: it has no step of its own and stays as it is (the pop-up palette of 2026-11-14 had one, `closeGreekPalette`, removed on 2026-11-15).
4. **A panel**: the cutting panel (`cancelSplit`, even from its own title field, as before), then the setting of « Redresser les formes » (`closeShapes(true)`, the focus back on its small button), then, once the focus is not in a text field, a select or an editable element (those keep their Esc: the title field gives the title back, a layer's name too), **a question inside the editor**: the deletion of the narration (`confirmDelete`) and the choice of the page of a PDF or the orientation of an image in the Fond tab (`BackgroundImageSection.cancelQuestion()`, nothing while its import runs).
5. **A tool mode**: the replay (`leaveReplay`, which refuses while a narration is recorded: a notice says so instead of doing nothing), then the manual crop (back to the selection tool). The drawing tools are no mode to close: choosing the line tool is not opening anything.
6. **The selection** is cleared.
7. **Back to the library**: `back()`, the back button's own function (`leaveRefused`: nothing during a narration recording or a video export, each with its notice), so the question is **the button's**, the same dialog with the same three answers: with unsaved changes (or a title typed and not committed) « Enregistrer et revenir » (`saveAndLeave`: the writes queued are waited for, a failed save or rename keeps the editor open with its banner (`saveError`, `conflict`, `titleError`), and a conflict leaves « Enregistrer comme copie »), « Revenir sans enregistrer » or « Rester »; with nothing unsaved the editor goes back at once. While the question is open step 1 applies: Esc answers « Rester ». The first version of this step saved without asking (`leaveSaving`); the user asked for the question on 2026-11-14 (Q21: a press that saves and leaves without a word was too easy to hit). A held key asks once: the dialog's own Esc ignores the repeats of the press that opened it (`Modal`).

**An equation being written is asked about first** (`askEquation`, `equations.md` §4) by everything that closes its panel, so by this step's `back()` too, but not by Esc's own step for the equation (it ends it, putting it down when valid, as it does a text frame; Esc never gets to this last step while the panel is open).

What the table in `lib/editor/shortcuts.ts` calls `escape` is this key (the entry was `deselect`). In a replay the key is the replay's own (`leaveReplay`, in `lib/editor/keys.ts`), handled by the same function.

## Undoing in the library

`Ctrl + Z` (not in a text field, not with an editor open: it has its own) and the « Annuler » button of a notice undo what the library just did, through `LibraryActivity` (`lib/library-activity.svelte.ts`, drawn by `ActivityBanner.svelte`). What can be undone: the trash (also of a binder), a duplication, a change of date, a turn, since 2026-11-14 (Q21), **a rearrangement of the free order of a binder** (drag between the cards, `Alt + arrow`, `Alt + Home`/`End`), and, since 2026-11-15, **a move of notes to another binder** (below) and **a drop on « Favoris » or on a tag**. No redo exists, so none was added.

**One pattern for every undo.** The action's notice offers « Annuler » for 8 seconds (it stays while the pointer or the focus is on it); the undo ends with `activity.undone(message)`: a plain notice (no button) that **says what was undone and what became of the notes**, polite to a screen reader (`role="status"`, `aria-live="polite"`), gone after the same delay, in the same banner (light and dark follow the banner's own colours). The texts: « Mise à la corbeille annulée : « Titre » est de retour dans son classeur. », « Copie annulée : « Titre (copie) » est à la corbeille. », « Changement de date annulé : « Titre » a retrouvé sa date. », « Rotation annulée : 3 notes ont retrouvé leur sens d'origine. », « Suppression du classeur annulée : « Classe » est rétabli avec ses 3 notes. », « Rangement annulé : « Titre » est revenue à sa place. » (several: « … : 3 notes sont revenues à leur place. »). An undo that cannot be done says so under the failures (`activity.refused`, `role="alert"`, until dismissed) and changes nothing.

**Ctrl + Z undoes the newest thing there is** (`nextUndoId`): a notice still on display, or a step the activity keeps beyond its notice (`show(…, { keep: true })`, at most 50). Only the free order uses the second: one rearranges, then steps back several times, long after the notice went. The notice of a move is a `group` (`order`): a new move replaces the notice before it, the older steps stay reachable by `Ctrl + Z`. It is not a live region (`silent`): the grid's own `announcement` already tells a screen reader « Beta déplacée en position 1 sur 3 ».

**Undos of the same note follow each other.** A step holds the stamps its notes had when it wrote them, and an undo refuses a note whose file has another one (changed elsewhere). An undo writes too: it hands the stamp it wrote over to the steps that held the one it replaced (`UndoneVersions`, `lib/undone-versions.ts`), so « turn, turn, undo, undo » works on one note. Only the undos of the library hand stamps over: a change made by the editor, another PC or an assistant between two undos is still refused. Undos run one after the other, and every write on notes waits its turn behind the one under way on the same library (`LibraryState.inOrder`): a move, a deletion or a retitle asked during a turn acts on the file as the turn leaves it. A note that is no longer at its path then is found by its id, but only if a single file had that id when the action was asked: a conflict copy carries the id of its original, which must never get what was asked on the copy. The error and the failures on display go when an action is asked, never when its turn comes (they may be those of the action before it).

**A binder deleted and brought back keeps its free order**: the order files of the binder and of its sub-binders are read before the deletion and written again after the notes are back, unless a file is there again (`orderChanged`: it is kept). When they cannot be written, the failures say so (`library.binder.orderLost`).

**Rules of the free order's undo** (`LibraryState.undoOrder`, `library-order.md` §2):

- Each move is a step (`before`, `after`, the titles). The undo goes **through the queue of the order writes** (`#orderChain`), after the moves still being written, then the listing is read again.
- **The moves of a held key are one step**: a repeated `Alt + arrow` (`event.repeat`) takes over the step of the same cards if it is the newest thing there is to undo. Pressed again, not held, each press is a step.
- **Never over a newer order.** The undo writes the former order only if the order the library holds is the one the step wrote (as far as notes still there go: a copy that was undone and is in the trash does not count), and Rust checks it again on the file it replaces (`set_binder_order` with `expected`: `orderChanged`). Otherwise it is refused with « Rangement non annulé : l'ordre du classeur a changé depuis (une note copiée, un autre ordinateur, une synchronisation). Le nouvel ordre est conservé. » and the older steps of that binder, which could not be applied either, are forgotten.
- **The history of the rearrangements is dropped with the view of the binder or the sort** (`LibraryState.view` and `order` are accessors): what `Ctrl + Z` undoes must be what the user has in front of them; a rearrangement of a binder one cannot see is the surprise to avoid. Showing the same binder again keeps it. A move the library could not write leaves no step.

**Rules of the move's undo** (`LibraryState.moveNotes` / `undoMove`, pure parts in `lib/library-move.ts`, `library-order.md` §2):

- **Every way of moving goes through `moveNotes`**: a drop on a binder of the sidebar or on « Toutes les notes » (the root), « Déplacer vers… » of a card's menu (its own dialog, `MoveDialog`). The command `move_notes` answers `{ moved: [{ from, to, stamp }], failed }` (like `trash_notes`: one note that fails does not stop the others, and a step is kept for the ones that moved); a note already in the binder is no step. The notice says « « Titre » déplacée dans « Classe/3e B ». » / « 3 notes déplacées dans « … ». » (the root is « Bibliothèque (racine) », as the move panel names it), is a polite live region, and its step is **kept beyond the notice** (`show(…, { keep: true })`, no group).
- **Reachable after the card left the view, and not tied to the view.** « Annuler » sits in the banner and `Ctrl + Z` in the window, neither depends on the grid. The step is **not** dropped when the view or the sort changes (unlike a rearrangement): the user often goes to look at the target binder before seeing the mistake. It is forgotten when it is undone, when fifty newer kept steps push it out, or with the library screen itself. A late `Ctrl + Z` is safe: each note is checked (below). `Ctrl + Z` still undoes the most recent thing there is (`nextUndoId`), whatever the kind.
- **Files.** `move_notes_back` takes, for each note, where it is now, **the stamp its file had when it was moved** (a move does not rewrite the file, and `move_notes` answers it) and its original path. `Library::move_back` refuses a note whose file has another stamp (`noteConflict`: changed since: a tag, a retitle, an edit, a sync) or that is not there (`noteNotFound`: moved again, renamed, trashed, deleted), puts back under the **original file name** (a ` (n)` suffix if taken, never over another note) and **makes the original binder again if it is gone** (refusing would leave the note where the user did not want it with no way back by `Ctrl + Z`; a renamed binder shows as a deleted one, and the notice says « Le classeur « Perso » n'existait plus : il a été recréé. »). The notes of one step that can go back do, the others are listed with the reason (« Une note n'a pas pu être remise dans son classeur : », « « Titre » : elle a été modifiée depuis ; elle reste où elle est. ») and the notice says how many went back; a name taken says « Son nom de fichier étant déjà pris dans ce classeur, elle s'appelle maintenant « … ». ». Nothing is overwritten and no note is lost.
- **The place in the free order.** A move does not write the order files: the note leaves its binder's view but its id stays in that binder's file, and lands in the target among the notes the order does not list (after the listed ones, oldest first). So the place is, as a rule, still in the source's file when the undo comes, and nothing is written. When a rearrangement of the source binder dropped the id meanwhile, the undo (`placeBack`) puts the note after the neighbour it had **if the other notes kept their relative order** (then the place is not a guess), and writes the order over the order read (`set_binder_order` with `expected`); otherwise the note goes to the **end** and the notice adds « L'ordre du classeur a changé depuis : elle a été placée à la fin. ». It goes through the **same queue** as the rearrangements (`#orderChain`), after the writes under way, and an order that changes again under the write is never overwritten (`orderChanged`: the note then simply comes back unlisted, after the listed ones). The note's id is also removed from the target binder's file when it lists it (an order refused there is left: a stale id is harmless, the order ignores it). Known quirk, not changed: a note moved into a binder whose file still lists its id (it was there before) lands at that old place, not at the end.
- **Dropping on « Favoris » or on a tag** (`dropOnFavorites` / `dropOnTag`, `takeBack`): the notice says « « Titre » ajoutée aux favoris. » / « Étiquette « maths » ajoutée à 3 notes. », the step is kept too, and the undo reads the library as it is now, finds each note **by its id** (a retitle renamed the file; a note whose id another file had too is only looked for at its path) and takes the star or the tag off only the notes **that this drop changed** (a note that was already a favourite or had the tag is not in the step), writing with the stamp it has now. A note that left the library is listed; one that already lost it counts as done. `Ctrl + Z` then says « Ajout aux favoris annulé : … » / « Étiquette annulée : … ». The star of a card, « Ajouter aux favoris » and « Étiquettes… » of a card's menu are **not** undoable (outside this request).

## The card's menu is where the actions on notes are

User request of 2026-11-15 (`docs/questions.md` Q23): no bar of buttons above the grid (`SelectionBar.svelte` is gone); every action on notes is in the menu of a card (`components/library/card-menu.ts`, built when the menu opens: not one menu kept up to date per card).

- **What it acts on** (`menuTargets`): the whole selection (`lib.selectedDisplayed`) when the card is part of it, else that note alone, the selection untouched. With several notes, the menu has a heading (`ContextMenu`'s `heading`: text with `role="presentation"`, not an entry, « 3 notes sélectionnées ») and leaves out « Renommer », « Changer la date… » and « Reprendre en mode direct »; « Assembler… » is there only from two notes.
- **Entries, in groups** (a rule above the first entry of each): open (Renommer, Reprendre en mode direct) · organise (Déplacer vers…, Étiquettes…, favourite, Changer la date…) · produce (Exporter…, Imprimer…, Assembler…, Dupliquer, Tourner à gauche, Tourner à droite) · Désélectionner (when `lib.selected` is not empty) · Mettre à la corbeille (`danger`). Each entry calls the function the bar's button called (`lib.openDialog(kind, notes)`, `lib.duplicateNotes`, `lib.turnNotes`, `lib.setFavorite` / `toggleFavorite`, `lib.trashNotes`, `lib.clearSelection`): the same dialogs, notices, undo steps and error handling. « Déplacer vers… » and « Étiquettes… » open `MoveDialog` and `TagsDialog` (`lib.moveDialog` / `lib.tagDialog`, the paths of the notes; modal, Escape closes), which replace the bar's two panels.
- **Ways to open it**: a right click, a pen's barrel button or a finger's long press (the `contextmenu` event: at the pointer), the keyboard's Menu key and Shift + F10 (no position: under the card's « ⋯ » button), and the « ⋯ » button itself. `Menu` has a `floating` mode (used by the cards): its button opens the same `ContextMenu` as the right click, just under the button, so a long menu stays inside the window and scrolls (`max-height`, `overflow-y`). A press on the button that closes the open menu does not open it again with the click that ends the gesture (`ContextMenu`'s `onclose(onTrigger)`). The binders' menus in the sidebar keep the list under their button.
- **What stays above the grid**: `.selection-count`, next to the title: « 3 notes sélectionnées » (plural message `library.selection.count`), a polite `role="status"` region that is always in the page (empty with no selection) so that a change is announced. The bar's two help lines (Ctrl + click…, the drag handle) are gone from the screen: the guides say them, and the handle's tooltip says what it does.
- **Kept**: `Delete`, `Ctrl + A`, `Escape`, `Ctrl + P`, `F2`, `Alt + arrows` (the cards' own keys, `Home.svelte` for the window's). `Delete`, `Escape` and `Ctrl + Z` act wherever the focus is but in a text field (a ticked box or the empty page is not one); from a card's box, `Delete` is for the ticked notes only, and a held `Delete` trashes once.
- **An assistant opens a note** only when no dialog is over the library (`dialogOpen()` in `Home.svelte`, the test of `Ctrl + P` too) and the tablet test is closed: otherwise the app answers that it is busy.

## Closing and quitting

`Ctrl + W` and `Ctrl + F4` close what is open, `Ctrl + Q` quits (`lib/close-keys.ts`). They work from a text field too.

- **A modal** closes as with Esc, if it may (`dismissible`), so a screen under it leaves those keys alone (`modalOpen()`).
- **The library**: Esc and those keys close the side panel, except a tablet test under way, which only stops by its button. With nothing open they do nothing: closing the app by a key meant for a dialog is the accident to avoid.
- **The editor**: they cancel a split, leave the replay, then go back to the library by the back button's rules (the question about unsaved changes, and, before it, the one about an equation being written). Esc has its own steps, above.
- **Live mode**: they act as Esc does, without deselecting first (`liveKeyAction`); in the presentation window, `Ctrl + Q` closes the window, since the question about quitting belongs to the control window.
- **`Ctrl + Q`** is handled once, in `App.svelte`, so that it also works on the first-run wizard. It goes through the same guards as `Alt + F4`, except that live mode asks first (`askBeforeQuitting`): `Alt + F4` there still ends without a question, and loses nothing.

**The guards** (`lib/editor/window-close.ts`) share one listener of `onCloseRequested`. Tauri destroys the window after each listener that does not prevent the close, so with one each, a screen with nothing to protect would close the window under a screen that was asking. The library's guard holds only with the library on display: dialogs say they are running with `beginWork()` (`lib/work.ts`), and the batch operations and the tablet's sync and registration are read from their states.

## The user guide

Code: `app/src-tauri/src/guide.rs`, `app/ui/src/lib/guide.ts`, `guide.svelte.ts`, `components/GuideNotice.svelte`.

The distribution archive puts the guides in a `guide` folder next to `ardoise.exe` (`guide.<lang>.html`, `assistant.<lang>.html`, made by `cargo xtask dist`). Four places open one through `openGuide(page)`: the **Guide** button of the library's top bar, the first block of the **Aide** tab of the editor and of live mode (`ShortcutsHelp.svelte`), the button of the settings' Assistant section, and **F1** (`App.svelte`, like `Ctrl + Q`: every screen, a text field too, once while held; `isGuideKey` in `lib/guide.ts`; listed in both shortcut tables as `guide`).

- **What opens.** The command `open_guide { page: 'guide' | 'assistant', language: 'fr' | 'en' }` finds `guide\<page>.<language>.html` from the folder of the running executable and opens it with the system's handler (`ShellExecuteW`, verb `open`; `xdg-open` off Windows). The interface never sends a path or an address: the two enums are all it chooses, and serde refuses any other value. The page must be a regular file whose real place (links resolved) is directly in the real `guide` folder; otherwise it does not count as there.
- **The web fallback.** When the page is not there (someone kept only the exe), the command opens the same guide on GitHub (`https://github.com/Belenos-Toutatis/ardoise/blob/main/docs/guide/<page>.<language>.md`, built from constants) and answers `web` instead of `local`. This is the only time Ardoise goes online, at the user's request, so the interface says it (`GuideNotice.svelte`, a status strip over any screen, closed by a button or after 12 s) and the buttons' tooltips announce it. A system that cannot open the page is an error (`guideUnavailable`), not a silent switch to the web.
- **Tests.** `ARDOISE_OPEN_LOG=<file>` makes the command append what it would open to that file instead of starting a browser (same answer): the journey `guide` (`app/e2e/journeys-guide.mjs`) uses it with a `guide` folder made and unmade next to its copy of the exe. In the browser stand-in (`mock-about.ts`) `mockGuide` records the requests.
