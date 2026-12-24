# Notes, library, rendering and Inkspace import (milestone M2)

Developer document (English). Requirements: SPEC §3.2–§3.4, §4.3, §4.4, §6.1–§6.3, §7, §9. Inkspace facts:
[inkspace-format.md](../research/inkspace-format.md) (read it entirely before touching the importer).

```
ardoise-ink       model.rs (fixed): Point, Stroke, Tool, Rgba  +  geometry: width per tool, outlines
     ^
ardoise-core      note.rs (fixed): Note, PageSize, Background, Paper, Template, Layer, Timing, Origin
     ^            format: the .ardoise ZIP + strokes.bin;  library: folders, tags, trash, watch, conflicts
ardoise-render    render_note(&Note, &RenderOptions) -> Image, encode_png  (signature fixed, tiny-skia)
     ^
ardoise-inkspace  locate, read (tracked file access), decode, convert to Note, compare with previews
     ^
app/src-tauri     ardoise.exe --import-inkspace [LocalState] [--library DIR] [--compare]
```

## Shared rules

- Units: page coordinates in device units (10 µm), `f32`, origin top-left, y down. A4 landscape page = 29700 × 21600.
  1 Inkspace page unit = 25 device units. Times: `Point::t` = ms since `Note::created` (unix ms).
- No `unwrap`/`expect`/panic on file or user data; typed errors (`thiserror`).
- Every write into the library goes through `ardoise_core::fsutil::write_atomic` (SPEC §3.4).
- Privacy: `testdata/private/` (git-ignored) holds the user's Inkspace copy; nothing from it is ever committed —
  no rendered PNG, no fixture, no excerpt. Publishable test data is synthetic and lives in `testdata/` elsewhere.

## ardoise-ink: geometry

- `Tool::width_at(stroke_width, pressure) -> f32`: diameter of the line at a point, monotone in pressure, and its
  exact inverse `Tool::pressure_for_width(stroke_width, diameter) -> f32` (the Inkspace import stores widths as
  pressures, so the round trip must reproduce the widths).
- `outline(&Stroke) -> Outline`: closed contour(s) in page coordinates, variable width along the stroke, centreline
  smoothed through the samples (Catmull-Rom or equivalent; the samples themselves are kept intact), round caps by
  default, tool-specific shapes (fountain pen: width depends on direction; highlighter: flat ends; brush: tapered).
  Robust to 0, 1 or 2 points, duplicated points, sharp turns, NaN-free.
- Pure Rust, no platform or I/O dependencies, so that the same code serves the exports (native) and the screen
  (through a Tauri command now; possibly WebAssembly later — the `wasm32-unknown-unknown` target is not installed
  on this PC and installing it needs the user's consent).

## ardoise-render

- `render_note(&Note, &RenderOptions) -> Result<Image, RenderError>` (signature fixed) with tiny-skia: background
  (paper colour, template in millimetres: lined 8 mm, Seyès, grid 5 mm, millimetric, dotted 5 mm; optional
  deterministic paper texture), then visible layers in order, strokes filled from `ardoise_ink::outline`, each tool
  with its look (pencil grain, felt-tip, brush, translucent highlighter, chalk), anti-aliased. `encode_png(&Image)`.
- **What lies under the ink** (`Ground` in `look.rs`, its twin for the screens `lib/ink-ground.ts`; `docs/questions.md` Q29)
  decides how the highlighter blends and when white ink is drawn black. It is chosen **per stroke, from its first point**, so
  that a stroke in progress never changes colour while it grows and equals the finished one; for a text frame or an equation,
  from the centre of its frame. Never from the whole page: a worksheet placed by the import (whole, in the middle) covers half
  of a landscape page, whose mean says nothing of the sheet nor of the margins.
  - *Zones*: the image's rectangle when the image is drawn (its *tone*: the mean colour of the part of it that is on the page,
    at its opacity over the paper), the paper elsewhere. The blackboard on: slate everywhere (its image is not drawn). No
    background drawn: white everywhere.
  - An image *counts* when it covers its place more than the paper shows through: opacity times the mean alpha of that part
    of 0.5 or more (`IMAGE_COUNTS_FROM`). A fainter one, one of opacity 0, or one described without readable pixels, is no
    image here: the paper decides everywhere, with the paper's own threshold.
  - A zone is *light* when, for the paper, its red, green and blue are all 200 or more (kraft is not), for the image, its
    luminance is 150 or more (a greyish photo of a sheet, a dense page of a textbook are). It is *dark* under a luminance of
    110: the highlighter is screened there, multiplied elsewhere.
  - Light ink (its red, green and blue all 200 or more, the highlighter excepted) is drawn black, its alpha kept and the note
    unchanged, when the zone it is **drawn** on is light and either the tool is the chalk or the zone the **note itself** gives
    it (paper and image, background drawn) is not light. The second case is ink that could be read where it was written
    and no longer is once the background is left out. Typed text and equations have no tool: that case alone.
  - So white chalk shows once the blackboard is off, white in slate margins and black on the worksheet between them; a white
    ballpoint on white paper or on a worksheet, even over slate, is correction fluid and stays white everywhere; on
    slate, kraft or a dark photo it is black without the background. A white pencil, ballpoint or felt tip used on the
    blackboard over a light page cannot be told from correction fluid once it is off: the guide says to write with the chalk.
  - Only the point-in-rectangle test is made per stroke. **Rust alone averages an image**, so that a screen and a file cannot
    disagree: `Picture` holds the mean of the whole image from its decoding, and `NoteView::image_tone` takes it, or, when the
    image reaches outside the page (cropped, « Pleine page »), averages once for the view the source rectangle left on it, the
    quarter turns undone. The screens receive the tone next to the picture of the paper it belongs to (`PaperPicture`: the
    answers of `render_background` and `live_page_background`; `tone` in the share's messages), `null` when the image does
    not count. The editor keeps both until the next ones are there; the live windows and the viewer show the paper's colour
    meanwhile and keep the tone, the viewer for 400 ms only (its picture may take long to come over the network).
  - Where the background is left out the image is not drawn but still decides: the exports, the copy, the prints and the MCP
    server's `render_note` give it to the renderer all the same. The question of the export and print dialogs and
    `render_note` decode it small when it is a JPEG (`Picture::decode_small`).
  - What is not a stroke goes by the place where it is: the selection's frame by its centre, the caret and the preview of an
    equation by the frame's, the projector's marks by the press.
- Deterministic output (no randomness without a fixed seed) so that reference images are stable.
- Reference images: synthetic notes covering every tool, colour, paper and template, rendered to `testdata/golden/`;
  a test compares fresh renders with a tolerance written in the test; `cargo xtask golden` regenerates them.

## ardoise-core: the `.ardoise` file and the library

- ZIP with `note.json` (format version, the `Note` metadata without strokes, plus unknown fields kept for forward
  compatibility), `strokes.bin` (compact binary: varint/zigzag deltas, documented byte by byte in
  `docs/file-format.md`), optional `original.bin` (tablet bytes, untouched), `thumb.png`, `audio.opus`,
  `background.*`, `text.json` (optional members are preserved when a note is rewritten).
- Versioned: a reader accepts every older version (committed synthetic fixtures per version in `testdata/format/`),
  refuses a newer major version with a clear error, and keeps unknown members/fields of newer minor versions.
- Library (SPEC §3.2, §3.4): notes are `YYYY-MM-DD Title.ardoise` files in a folder tree (sub-folders = binders);
  list/read, create (unique file names), save with a modification-time check (a note changed on another PC is not
  overwritten silently), rename (renames the file), move, tags, trash in `_ardoise/trash/` with restore and purge after
  30 days, folder watching (debounced events), detection of Nextcloud conflict copies
  (`… (conflicted copy YYYY-MM-DD HHMMSS).ardoise` and the localised variants), temporary `.part` files ignored.

## ardoise-inkspace

- Locate `%LOCALAPPDATA%\Packages\D91E29CF.InkspaceApp_*\LocalState`. Every file read goes through one tracked
  reader (it records each path), so a test can prove that nothing under `LocalState\db\` is read except
  `db\notes\<id>\preview_*.png` (used only for the comparison). Never open the `db\` LevelDB: its `profile` key holds
  an access token and an e-mail address.
- Read `WacomCloudDb\_` into memory (rusty-leveldb on an in-memory environment), so nothing is ever written next to
  the data and the original folder is never modified (SPEC §6.3). rusty-leveldb passes over damaged blocks and records in
  silence, so `integrity.rs` first verifies the checksums of the live files (manifest, logs, tables): a damaged manifest or
  log refuses the import (what is lost can be any note), a damaged table block gives the range of its keys, and a note with
  a node in that range, or without one of its nodes, is a failure (`inkspaceNoteDamaged`), never a note with less ink. A
  last record cut short, by the end of the log or by zeros up to it (a crash, a power cut), is ignored as LevelDB does; a
  file cut exactly where its last record starts cannot be told from a whole one.
- Decode per research §8; convert to `Note`: page coordinates ×25 with the page transform applied (landscape =
  29700 × 21600), Catmull-Rom duplicated end points dropped, ballpoint tool, colour, per-point width turned into
  pressure with `Tool::pressure_for_width` (a width factor may be tuned to match Inkspace's slightly thinner brush),
  timing from `pointsPerSecond`/`creationDate` or synthesised (`Timing::Synthesized`), `Origin::Inkspace`. An idle time of
  more than an hour between two recorded strokes lasts an hour: `Point::t` holds 49.7 days from the note's creation, and a
  page taken up again months later must keep its rhythm and room to go on.
- Comparison with `preview_<lastModifiedDate>.png`: render at 0.04 px/unit (1 px = 1 Inkspace unit), ink mask =
  luminance < 200, scores: IoU and "ink within 1 px" in both directions. Thresholds fixed in the test (research
  suggests within-1-px ≥ 0.99 and IoU ≥ 0.80).
- `ardoise.exe --import-inkspace [LocalState] [--library DIR] [--compare]`: imports every note into the library
  (binder `Inkspace`, original dates, Inkspace id kept to avoid duplicates on a second import) and prints a table and
  `N/N notes importées`.

### Import from the interface (M10 review)

- **Detection** (`locate.rs`): the rules are platform-free (`packages_dirs(env)` / `locate_with_env(reader, env)`, the
  environment passed in, tested on fake trees): `%LOCALAPPDATA%\Packages`, then `%USERPROFILE%\AppData\Local\Packages`
  when that is another folder, first `D91E29CF.InkspaceApp_*` package (case-insensitive) whose `LocalState` has
  `WacomCloudDb\_`. Research §1 knows no other location of Inkspace 3's notes. `locate_local_state` uses the process
  environment on Windows and finds nothing elsewhere. A folder chosen by hand goes through `local_state_in`: a
  LocalState (or a copy under any name), the package folder, `WacomCloudDb`, `WacomCloudDb\_`, or a `Packages` folder;
  existence checks only (only a folder named `Packages` is listed), so picking `db\` by mistake reads nothing.
- **One implementation** (`app/src-tauri/src/import.rs`): `read_notes` (the crate's in-memory import, errors mapped to
  `inkspaceUnreadable` / `inkspaceDamaged` / `inkspaceTooLarge`; `Previews::Skip` except for `--compare`, so the
  interface's import never even looks under `db\`), `survey` (counts for the dialog: notes, already imported,
  unreadable), `save_into_library` / `import_into_library` (binder validated by `Library::binder_dir` before anything
  is read; `inkspaceTarget` when the binder resolves inside the LocalState or inside any `D91E29CF.InkspaceApp_*`
  folder, or cannot be resolved at all; each note written atomically by `Library::create` with its thumbnail;
  per-note failures with their code: `inkspaceNoteDamaged` for a note that cannot be decoded, the library's code for a
  note that cannot be written). `import/cli.rs` is the console front end (French table, `--compare`).
- **Progress**: `{ done, total }` over the notes to write (readable, not imported before), so it matches the dialog's
  « Importer N notes »; notes that cannot be decoded and notes imported before are counted in the report only.
- **Dedup**: on the note id, which is UUID v5 of Inkspace's id (and page index), looked up in the library listing
  and in the trash's records. It survives edits, renames, moves and the kept part of a split; a trashed note is not
  brought back. A note file that cannot be listed (damaged, newer version) is not known, so its Inkspace note would be
  imported again (a ` (2)` file); accepted, since such a file needs the user's attention anyway.
- **Cancel**: a flag checked before each note (`inkspace_cancel`), reset when an import starts; the notes written stay
  complete and the report says `cancelled`; the next import skips them. The dialog enables « Arrêter l'import » at the
  first progress event (sent once the database is read), so a stop can never reach Rust before the import has begun
  and be lost.
- **One at a time** inside the app (`inkspaceBusy`). Not across processes: `--import-inkspace --library` run while
  the app imports into the same library could write a note twice (a ` (2)` file with the same id). The command line
  is a development tool; documented rather than locked.
- **Commands**: `inkspace_detect` → LocalState or null; `inkspace_inspect(path)` → `InkspaceSource`;
  `inkspace_import(path, binder, onProgress: Channel<{done,total}>)` → `LibraryImport` (`{ binder, total, imported,
  skipped, failed: [{ inkspaceId, created, code, message }], cancelled }`), one import at a time (`inkspaceBusy`);
  `inkspace_cancel`. All run on blocking threads.
- **Interface**: sidebar entry « Importer depuis Inkspace… » (`InkspaceImportDialog.svelte`), and an offer in the
  first-run wizard when Inkspace is detected (`inkspaceOffer.pending` opens the dialog on the library screen; the user
  still confirms there). Folder picker hook for the journeys: `window.__ardoiseE2eFolderPath`.
- **Test data**: the synthetic Inkspace builder is the crate's `synthetic` module (feature `synthetic`, enabled by the
  app and by the crate's own tests through a self dev-dependency); `ardoise.exe --create-demo-inkspace DIR` writes four
  made-up notes into a new or empty DIR (refuses anything else, so real Inkspace data cannot be touched). The journey
  `app/e2e/journeys-m10-inkspace.mjs` puts such a folder where detection looks (the runner already points
  `LOCALAPPDATA` to the run's folder).

## Decisions made while building M2

- **Width semantics.** `Stroke::width` is the full-pressure diameter for every tool (the major axis for the fountain
  pen; nominal for the brush, which tapers, and chalk, which varies ±12 %). `diameter = width × (min + (1 − min) ×
  pressure^gamma)` with per-tool `min`/`gamma` (`ardoise-ink/src/geometry.rs`); `pressure_for_width` is its exact
  inverse. The ballpoint is linear (min 0.45), and its outline has exactly that diameter at each sample.
- **Fill rule.** Outlines must be filled with the non-zero rule (tiny-skia `Winding`, SVG/canvas `nonzero`).
- **Layers.** Strokes on hidden layers are not drawn; a stroke whose layer index has no entry is drawn on top rather
  than lost (the file format refuses to write such a note anyway).
- **Screen geometry.** `note_outlines(path)` (Tauri command, `app/src-tauri/src/notes.rs`) returns SVG path data
  computed by `ardoise_ink::outline`, the function the renderer uses: the screen and the exports cannot diverge.
- **Inkspace widths.** Tuned on `render_note` against Inkspace's previews: diameter = stored width × 1.0 for timed
  strokes, × 1.1 for untimed ones; the 22 notes of the development PC score IoU 0.942–0.969 with every ink pixel
  within 1 px both ways (threshold 0.90 / 0.99). Not an artefact of tuning on the scored notes: a two-fold
  cross-validation (tune on half the notes, score the other half) picks the same factors and every held-out note
  passes, and the untuned mapping (factor 1.0 everywhere) passes too (min IoU 0.925).
- **Release profile.** tiny-skia, ardoise-ink and ardoise-render are built with `opt-level = 3` (about 2× faster
  rendering) while the rest favours size; the executable is about 9 MB.
- **Conflict copies.** Nextcloud's markers are not translated (`src/common/utility.cpp` in nextcloud/desktop):
  `(conflicted copy [user ]YYYY-MM-DD HHMMSS)`, legacy `_conflict-YYYYMMDD-HHMMSS`, `(case clash from …)`; other
  wordings (Dropbox, French "copie en conflit") are recognised by a conflict word plus a date in the last
  parenthesised group.
