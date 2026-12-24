// M17 journey, the sound while writing in the editor (docs/design/paper-projection-narration.md §7): « son pendant qu'on
// écrit dans l'éditeur », run with `--simulated-microphone` (the PC's own microphone is never switched on: Rust records
// a synthetic voice, `narration/simulated.rs`). Helpers in `m17-helpers.mjs`.
//
// On a demo note with ink: Son opens on « Pendant que j'écris »; the picker lists the simulated microphone; a recording
// with two pen strokes 1.5 s apart; « Arrêter » saves note and sound at once (no unsaved marker). In the file: an
// `audio.opus` in note time (`ARDOISE_BASE=note`) starting about a second after the old ink, the new strokes after the
// old ink and on the sound's clock (a stroke's note time less the sound's start is its pen-down wall time less the
// sound's first sample). The replay with the narration lasts to the sound's end and shows the first new stroke at its
// instant; the video estimate counts the narration; a new recording asks before replacing: « Garder l'ancienne »
// records nothing, « Remplacer » records a sound that starts after the newest stroke.
//
// « découper une note et son son » (Q29, `docs/design/media.md`, "A narration shared by a split"): two strokes recorded
// 2.5 s apart, « Découper » between them; the sound is left whole at first, « Couper aussi le son » shows its slider and
// the lengths of the two sounds. Both files then hold their part, the passage around the cut in both, each stroke as far
// into the sound as before; WebView2 decodes each of them to the length its file says. The new note, one stroke longer
// than its sound, is replayed past the end of it: the sound is played once, and never starts over (WebView2 gives an
// element 0.4 s more than what it plays).
//
// Written without a run (packages D and F were not merged when this was written): the selectors are the doc's and
// vitest's (`Editor.sound.test.ts`); the lines that rely on package F's simulated microphone carry `M17-F: check`.
import { basename } from 'node:path';
import { noteOnDisk, opusTags, penStroke } from './m17-helpers.mjs';
import { EDITOR_STROKES, card, closeEditor, notesOf, text } from './journeys-m12-resume.mjs';
import { openTab, tabPanel } from './side-panel.mjs';

const j = JSON.stringify;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const SOUND = tabPanel('sound');
const strokeCount = `document.querySelectorAll(${j(EDITOR_STROKES)}).length`;
const canvasBox = `(() => { const r = document.querySelector('.editor svg.canvas').getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; })()`;
const phase = `(document.querySelector(${j(`${SOUND} .record`)})?.dataset.phase ?? null)`;
const invoke = (command, args = {}) => `window.__TAURI_INTERNALS__.invoke(${j(command)}, ${j(args)})`;

/** A horizontal line of `n` points across the canvas box at height `fy` (fractions of the box). */
const across = (box, fy, fx0 = 0.3, fx1 = 0.7, n = 20) =>
  Array.from({ length: n + 1 }, (_, i) => ({ x: box.x + box.w * (fx0 + ((fx1 - fx0) * i) / n), y: box.y + box.h * fy }));

/** The latest sample time of `strokes` (decoded from `strokes.bin`), -1 without any. */
const lastTime = (strokes) => strokes.reduce((last, s) => s.points.reduce((m, p) => Math.max(m, p.t), last), -1);

/** The part of a catalog text before its first `{placeholder}`: what a message with a variable starts with. */
const lead = (value) => value.split('{')[0];

/** Opens the recording panel of Son (unless it is open) and presses « Démarrer ». */
async function pressStart(app) {
  await openTab(app, 'sound');
  const start = `${SOUND} [data-action="narration-start"]`;
  if (!(await app.evaluate(`document.querySelector(${j(start)}) !== null`))) {
    await app.click(`${SOUND} [data-action="narration-open"]`);
    await app.waitFor(`document.querySelector(${j(start)}) !== null`, 'the start button of the recording');
  }
  await app.click(start);
}

/**
 * The wall clock (Unix ms, this process's clock) at which the recording under way began, from its elapsed time:
 * read in the middle of the round trip.
 */
async function recordingStartWall(app) {
  const before = Date.now();
  const status = await app.evaluate(invoke('narration_status'));
  const after = Date.now();
  if (status?.state !== 'recording') throw new Error(`the narration status is ${j(status)} while recording`);
  return (before + after) / 2 - status.elapsedMs;
}

/** Presses « Arrêter », then waits for the note and its sound to be saved (the notice, no unsaved marker). */
async function stopAndSave(app, l, path) {
  const before = noteOnDisk(path).audio;
  await app.click(`${SOUND} [data-action="narration-stop"]`);
  // The file itself first: the notice of an earlier recording may still be on screen, and the header says « Enregistré »
  // before the save that follows the stop has begun.
  const deadline = Date.now() + 20_000;
  for (;;) {
    let audio = null;
    try {
      audio = noteOnDisk(path).audio;
    } catch {
      // Being replaced (an atomic rename): read again.
    }
    if (audio && !(before && audio.equals(before))) break;
    if (Date.now() > deadline) throw new Error('timed out waiting for the new sound in the file');
    await sleep(100);
  }
  await app.waitFor(
    `(document.querySelector('.editor-notice')?.textContent ?? '').startsWith(${j(lead(l('editor.sound.saved')))})`,
    'the notice that the sound is saved with the strokes',
    20_000,
  );
  await app.waitFor(`document.querySelector('.editor')?.dataset.dirty === 'no'`, 'the note saved (no unsaved marker)');
  await app.waitFor(`document.querySelector(${j(`${SOUND} [data-slot="narration-stored"]`)}) !== null`, 'the stored narration in Son');
}

export const writingSoundJourneys = [
  {
    name: 'son pendant qu’on écrit dans l’éditeur',
    args: ['--simulated-microphone'],
    async run(app, check) {
      const l = (key) => text(app.language, key);
      let path;
      let before;
      let oldLast;
      let box;
      const downs = [];
      let soundWall;
      let first;

      await check('ouvrir une note de démonstration écrite : le dernier instant de son encre, lu dans le fichier', async () => {
        await app.waitFor(`document.querySelectorAll('.note-card').length > 0`, 'the demo notes');
        await app.click('.note-card .card-open');
        await app.waitFor(`${strokeCount} > 0`, 'the strokes of the note');
        // The page is fitted once the editor has measured its stage.
        await sleep(400);
        path = await app.evaluate(`document.querySelector('.editor')?.dataset.path ?? null`);
        before = noteOnDisk(path);
        if (before.audio) throw new Error('the demo note already has a narration');
        oldLast = lastTime(before.strokes);
        if (!(oldLast > 0)) throw new Error(`the demo note's ink ends at ${oldLast}`);
        box = await app.evaluate(canvasBox);
      });

      await check('Son : « Pendant que j’écris » est le mode par défaut ; le choix des micros donne « Simulated microphone »', async () => {
        await openTab(app, 'sound');
        const mode = await app.evaluate(`(() => {
          const group = document.querySelector(${j(`${SOUND} [data-field="narration-mode"]`)});
          return group ? { role: group.getAttribute('role'), checked: group.querySelector('input:checked')?.value ?? null, labels: [...group.querySelectorAll('label')].map((x) => x.textContent.trim()) } : null;
        })()`);
        if (mode?.role !== 'radiogroup') throw new Error(`the mode switch is ${j(mode)}`);
        if (mode.checked !== 'writing') throw new Error(`the mode shown by default is ${j(mode.checked)}`);
        if (j(mode.labels) !== j([l('editor.sound.modeWriting'), l('editor.sound.modeReplay')])) throw new Error(`the modes are ${j(mode.labels)}`);
        const open = `${SOUND} [data-action="narration-open"]`;
        if (!(await app.evaluate(`(document.querySelector(${j(open)})?.textContent ?? '').includes(${j(l('editor.sound.recordWriting'))})`))) {
          throw new Error('the Son tab has no « Enregistrer en écrivant »');
        }
        await app.click(open);
        // M17-F: check (the simulated microphone is the one device listed, and the default).
        await app.waitFor(
          `[...document.querySelectorAll(${j(`${SOUND} select[data-field="microphone"] option`)})].some((o) => o.textContent.includes('Simulated microphone'))`,
          'the simulated microphone in the list',
          15_000,
        );
      });

      await check('Démarrer, deux traits au stylet à 1,5 s d’écart, 1 s de plus, Arrêter : note et son enregistrés ensemble', async () => {
        await app.click(`.toolbar button[title="${l('editor.modes.pen')}"]`).catch(() => {
          // The pen is the editor's tool by default.
        });
        await pressStart(app);
        await app.waitFor(`${phase} === 'recording'`, 'the recording', 15_000);
        await app.waitFor(`document.querySelector('[role="tab"][data-tab="sound"]')?.dataset.dot === 'rec'`, 'the red dot on Son');
        soundWall = await recordingStartWall(app);
        await sleep(300);
        downs.push(Date.now());
        await penStroke(app, across(box, 0.8));
        await sleep(1500);
        downs.push(Date.now());
        await penStroke(app, across(box, 0.88));
        await app.waitFor(`${strokeCount} === ${before.strokes.length + 2}`, 'the two strokes in the editor');
        await sleep(1000);
        await stopAndSave(app, l, path);
      });

      await check('le fichier : audio.opus en temps de la note, après l’encre ; les traits sur l’horloge du son, après l’ancienne encre', async () => {
        const saved = noteOnDisk(path);
        if (!saved.audio) throw new Error(`the note has no audio.opus (members ${j(saved.names)})`);
        const tags = opusTags(saved.audio);
        if (tags.BASE !== 'note') throw new Error(`the narration's base is ${j(tags.BASE)} (tags ${j(tags)})`);
        const start = Number(tags.START_MS);
        if (!(start >= oldLast + 500 && start <= oldLast + 1300)) {
          throw new Error(`the sound starts at ${start} ms, the old ink ends at ${oldLast} ms: expected within [${oldLast + 500}, ${oldLast + 1300}]`);
        }
        if (saved.strokes.length !== before.strokes.length + 2) throw new Error(`the file has ${saved.strokes.length} strokes, expected ${before.strokes.length + 2}`);
        const added = saved.strokes.slice(before.strokes.length);
        first = added[0].points[0].t;
        const second = added[1].points[0].t;
        if (!(first > oldLast)) throw new Error(`the first new stroke starts at ${first}, inside the old ink (ends ${oldLast})`);
        if (!(second > first)) throw new Error(`the new strokes are not in order: ${first}, ${second}`);
        // A stroke's note time less the sound's start = its pen-down wall time less the sound's first sample (M17-F: check).
        const offset = first - start;
        const wall = downs[0] - soundWall;
        if (Math.abs(offset - wall) > 150) {
          throw new Error(`the first stroke is ${offset} ms into the sound, drawn ${Math.round(wall)} ms after it began: more than 150 ms apart`);
        }
        const gap = second - first;
        const drawn = downs[1] - downs[0];
        if (Math.abs(gap - drawn) > 150) throw new Error(`the strokes are ${gap} ms apart in the note, ${drawn} ms apart on the wall clock`);
        // The old ink is untouched.
        if (j(saved.strokes.slice(0, before.strokes.length)) !== j(before.strokes)) throw new Error('the old ink changed');
      });

      await check('Relecture avec la narration : elle dure jusqu’à la fin du son, et montre le premier nouveau trait à son instant', async () => {
        const info = await app.evaluate(`${invoke('narration_info', { path })}`);
        if (info?.base !== 'note' || !(info.durationMs > 2000)) throw new Error(`the narration is ${j(info)}`);
        await app.key('r');
        await app.waitFor(`document.querySelector('.replay-bar') !== null`, 'the replay');
        await app.waitFor(`document.querySelector('[data-action="replay-narration"]') !== null`, 'the narration switch');
        await app.click('[data-action="replay-narration"]');
        await app.waitFor(`document.querySelector('.replay-bar audio') !== null || document.querySelector('audio') !== null`, 'the narration’s sound', 15_000);
        const max = Number(await app.evaluate(`document.querySelector('[data-action="replay-seek"]')?.max ?? 0`));
        if (!(max >= info.startMs + info.durationMs - 50)) throw new Error(`the replay lasts ${max} ms, the sound ends at ${info.startMs + info.durationMs} ms`);
        const seek = (ms) =>
          app.evaluate(`(() => {
            const el = document.querySelector('[data-action="replay-seek"]');
            el.value = String(${ms});
            el.dispatchEvent(new Event('input', { bubbles: true }));
            return true;
          })()`);
        // Speed 1, nothing cut: the replay instant of a sample is its note time.
        await seek(first - 150);
        await app.waitFor(`${strokeCount} === ${before.strokes.length}`, 'the page just before the first new stroke (without it)');
        await seek(first + 150);
        await app.waitFor(`${strokeCount} === ${before.strokes.length + 1}`, 'the page just after (with it)');
        await app.key('r');
        await app.waitFor(`document.querySelector('.replay-bar') === null`, 'the end of the replay');
      });

      await check('estimation de la vidéo MP4 avec la narration : la narration comptée, la vidéo jusqu’à la fin du son', async () => {
        const info = await app.evaluate(`${invoke('narration_info', { path })}`);
        const options = {
          format: 'mp4',
          resolution: '720p',
          frameRate: 30,
          timing: { kind: 'speed', speed: 1 },
          trimPauses: false,
          background: true,
          holdEndSeconds: 0,
          narration: true,
        };
        const estimate = await app.evaluate(`${invoke('estimate_video_export', { source: { path }, options })}`);
        if (!(estimate?.narrationMs > 0)) throw new Error(`the estimate has no narration: ${j(estimate)}`);
        if (Math.abs(estimate.narrationMs - info.durationMs) > 100) throw new Error(`the estimate counts ${estimate.narrationMs} ms of narration, the note has ${info.durationMs}`);
        if (!(estimate.durationMs >= info.startMs + info.durationMs - 100)) {
          throw new Error(`the video lasts ${estimate.durationMs} ms, the sound ends at ${info.startMs + info.durationMs} ms`);
        }
      });

      await check('enregistrer à nouveau : la question d’abord ; « Garder l’ancienne » n’enregistre rien', async () => {
        const sound = noteOnDisk(path).audio;
        await pressStart(app);
        const question = `${SOUND} [data-slot="replace-question"]`;
        await app.waitFor(`document.querySelector(${j(question)}) !== null`, 'the replace question');
        const said = await app.evaluate(`document.querySelector(${j(question)}).textContent`);
        if (!said.includes(lead(l('narration.record.replaceQuestion')))) throw new Error(`the question says ${j(said)}`);
        await app.click(`${SOUND} [data-action="narration-replace-no"]`);
        await app.waitFor(`document.querySelector(${j(question)}) === null`, 'the question to go');
        await sleep(500);
        if ((await app.evaluate(phase)) !== 'idle') throw new Error('a recording started after « Garder l’ancienne »');
        const status = await app.evaluate(invoke('narration_status'));
        if (status?.state === 'recording') throw new Error('Rust records after « Garder l’ancienne »');
        if (!noteOnDisk(path).audio.equals(sound)) throw new Error('the narration changed');
      });

      await check('« Remplacer » : un nouveau son, qui commence après le trait le plus récent', async () => {
        const newest = lastTime(noteOnDisk(path).strokes);
        await app.click(`${SOUND} [data-action="narration-start"]`);
        await app.waitFor(`document.querySelector(${j(`${SOUND} [data-slot="replace-question"]`)}) !== null`, 'the replace question');
        await app.click(`${SOUND} [data-action="narration-replace-yes"]`);
        await app.waitFor(`${phase} === 'recording'`, 'the new recording', 15_000);
        await sleep(1500);
        await stopAndSave(app, l, path);
        const saved = noteOnDisk(path);
        const tags = opusTags(saved.audio);
        const start = Number(tags.START_MS);
        if (tags.BASE !== 'note') throw new Error(`the new narration's base is ${j(tags.BASE)}`);
        if (!(start > newest)) throw new Error(`the new sound starts at ${start} ms, before the newest stroke (${newest} ms)`);
        if (!(start <= newest + 1300)) throw new Error(`the new sound starts at ${start} ms, long after the newest stroke (${newest} ms)`);
        if (saved.strokes.length !== before.strokes.length + 2) throw new Error('the strokes changed with the new sound');
      });
    },
  },
  {
    name: 'découper une note et son son',
    args: ['--simulated-microphone'],
    async run(app, check) {
      const l = (key) => text(app.language, key);
      const PANEL = '.split-panel';
      const OVERLAP = 1000;
      const info = (path) => app.evaluate(invoke('narration_info', { path }));
      /** Sets a slider as a hand does; answers the value it took. */
      const slide = (selector, value) =>
        app.evaluate(`(() => {
          const el = document.querySelector(${j(selector)});
          el.value = ${j(String(value))};
          el.dispatchEvent(new Event('input', { bubbles: true }));
          return Number(el.value);
        })()`);
      let path;
      let whole;
      let first;
      let second;
      let at;
      let created;

      await check('enregistrer deux traits à 2,5 s d’écart dans une note de démonstration', async () => {
        await app.waitFor(`document.querySelectorAll('.note-card').length > 0`, 'the demo notes');
        await app.click('.note-card .card-open');
        await app.waitFor(`${strokeCount} > 0`, 'the strokes of the note');
        await sleep(400);
        path = await app.evaluate(`document.querySelector('.editor')?.dataset.path ?? null`);
        const before = noteOnDisk(path);
        const box = await app.evaluate(canvasBox);
        await pressStart(app);
        await app.waitFor(`${phase} === 'recording'`, 'the recording', 15_000);
        await sleep(1500);
        await penStroke(app, across(box, 0.8));
        await sleep(2500);
        await penStroke(app, across(box, 0.88));
        await app.waitFor(`${strokeCount} === ${before.strokes.length + 2}`, 'the two strokes in the editor');
        await sleep(1500);
        await stopAndSave(app, l, path);
        whole = { ...noteOnDisk(path), info: await info(path) };
        [first, second] = whole.strokes.slice(before.strokes.length);
        const gap = second.points[0].t - lastTime([first]);
        if (!(gap > 1500)) throw new Error(`the two strokes are ${gap} ms apart`);
      });

      await check('Découper : le son est laissé entier au départ ; « Couper aussi le son » montre le curseur et les deux durées', async () => {
        await app.click(`.toolbar button[title=${j(l('editor.split.hint'))}]`);
        await app.waitFor(`document.querySelector('${PANEL} .split-sound') !== null`, 'the choice about the sound');
        const start = await app.evaluate(`({
          choice: document.querySelector('${PANEL} .split-sound input:checked')?.value ?? null,
          slider: document.querySelector('${PANEL} [data-field="sound-overlap"]') !== null,
          said: document.querySelector('${PANEL} [data-slot="split-narration"]')?.textContent.trim() ?? null,
        })`);
        if (start.choice !== 'whole' || start.slider) throw new Error(`the panel opens on ${j(start)}`);
        at = await slide(`${PANEL} input[type="range"]`, Math.round((lastTime([first]) + second.points[0].t) / 2));
        if (!(at > lastTime([first]) && at < second.points[0].t)) throw new Error(`the cut is at ${at}, not between the strokes`);
        await app.click(`${PANEL} .split-sound input[value="cut"]`);
        await app.waitFor(`document.querySelector('${PANEL} [data-field="sound-overlap"]')?.value === '2000'`, 'the slider, at two seconds');
        const spoken = await app.evaluate(`document.querySelector('${PANEL} [data-field="sound-overlap"]').getAttribute('aria-valuetext')`);
        if (!/^2\s/.test(spoken)) throw new Error(`the slider says ${j(spoken)}`);
        if ((await slide(`${PANEL} [data-field="sound-overlap"]`, OVERLAP)) !== OVERLAP) throw new Error('the slider did not move');
        const said = await app.evaluate(`document.querySelector('${PANEL} [data-slot="split-narration"]')?.textContent ?? ''`);
        if (said.trim() === start.said || !/\d:\d\d.*\d:\d\d/s.test(said)) throw new Error(`the panel does not give the two lengths: ${j(said)}`);
      });

      await check('les deux fichiers : chacun son morceau, le passage autour de la coupure dans les deux, les traits en face du son', async () => {
        const known = new Set(notesOf(app.library).map((n) => n.path));
        await app.click(`${PANEL} button.primary`);
        await app.waitFor(`document.querySelector('${PANEL}') === null`, 'the end of the split', 20_000);
        const added = notesOf(app.library).filter((n) => !known.has(n.path));
        if (added.length !== 1) throw new Error(`${added.length} new notes`);
        created = added[0].path;
        const kept = { ...noteOnDisk(path), info: await info(path) };
        const moved = { ...noteOnDisk(created), info: await info(created) };
        for (const [what, note] of Object.entries({ kept, moved })) {
          if (!note.audio) throw new Error(`the ${what} note has no sound`);
          const tags = opusTags(note.audio);
          if (tags.BASE !== 'note' || Number(tags.START_MS) !== note.info.startMs) throw new Error(`the tags of the ${what} note are ${j(tags)}, its narration ${j(note.info)}`);
        }
        const near = (value, wanted, what, slack = 2) => {
          if (Math.abs(value - wanted) > slack) throw new Error(`${what}: ${value} ms, expected ${wanted} ms`);
        };
        near(kept.info.startMs, whole.info.startMs, 'the first sound starts', 0);
        near(kept.info.startMs + kept.info.durationMs, at + OVERLAP, 'the first sound ends');
        near(kept.info.durationMs + moved.info.durationMs, whole.info.durationMs + 2 * OVERLAP, 'the two sounds together');
        // The second stroke starts the new note, as far into its sound as it was, less what stayed.
        if (moved.strokes.length !== 1 || moved.strokes[0].points[0].t !== 0) throw new Error('the new note does not start with the second stroke');
        const gone = whole.info.durationMs - moved.info.durationMs;
        near(0 - moved.info.startMs, second.points[0].t - whole.info.startMs - gone, 'the second stroke in its sound');
        near(-moved.info.startMs, second.points[0].t - at + OVERLAP, 'the sound before the second stroke');
        const last = kept.strokes.at(-1);
        if (last.points[0].t !== first.points[0].t) throw new Error('the first stroke moved');
        await app.waitFor(
          `(document.querySelector(${j(`${SOUND} [data-slot="narration-stored"]`)})?.textContent ?? '').includes('0:0${Math.floor(kept.info.durationMs / 1000)}')`,
          'the Son tab with the shorter sound',
        );
      });

      await check('WebView2 décode chacun des deux sons, de la durée que dit son fichier', async () => {
        for (const file of [path, created]) {
          const { audio } = noteOnDisk(file);
          const { durationMs } = await info(file);
          const played = await app.evaluate(`(async () => {
            const bytes = Uint8Array.from(atob(${j(audio.toString('base64'))}), (c) => c.charCodeAt(0));
            const sound = await new OfflineAudioContext(1, 1, 48000).decodeAudioData(bytes.buffer);
            const samples = sound.getChannelData(0);
            const loudest = (from, to) => samples.subarray(from, to).reduce((m, v) => Math.max(m, Math.abs(v)), 0);
            return { ms: sound.duration * 1000, loudest: loudest(0, samples.length) };
          })()`);
          if (Math.abs(played.ms - durationMs) > 25) throw new Error(`WebView2 decodes ${played.ms} ms, the file says ${durationMs} ms`);
          if (!(played.loudest > 0.01)) throw new Error('the sound is silent');
        }
      });

      await check('la nouvelle note : sa vidéo compte sa narration, qui commence avant le premier trait', async () => {
        const { durationMs } = await info(created);
        const options = {
          format: 'mp4',
          resolution: '720p',
          frameRate: 30,
          timing: { kind: 'speed', speed: 1 },
          trimPauses: false,
          background: true,
          holdEndSeconds: 0,
          narration: true,
        };
        const estimate = await app.evaluate(invoke('estimate_video_export', { source: { path: created }, options }));
        if (Math.abs(estimate.narrationMs - durationMs) > 100) throw new Error(`the video counts ${estimate.narrationMs} ms of narration, the note has ${durationMs}`);
        if (!(estimate.durationMs >= durationMs - 100)) throw new Error(`the video lasts ${estimate.durationMs} ms, its sound ${durationMs}`);
      });

      await check('la nouvelle note relue au-delà de la fin de son son : le son est joué une fois, sans repartir du début', async () => {
        const { durationMs } = await info(created);
        await closeEditor(app);
        await app.click(`${card(basename(created))} .card-open`);
        await app.waitFor(`document.querySelector('.editor')?.dataset.path === ${j(created)}`, 'the new note in the editor');
        await app.waitFor(`${strokeCount} === 1`, 'its stroke');
        await sleep(400);
        // One more stroke: it is written after the end of the sound, so the replay goes on past it.
        await app.click(`.toolbar button[title="${l('editor.modes.pen')}"]`);
        await penStroke(app, across(await app.evaluate(canvasBox), 0.5));
        await app.waitFor(`${strokeCount} === 2`, 'the stroke added');
        await app.key('s', { ctrl: true });
        await app.waitFor(`document.querySelector('.editor')?.dataset.dirty === 'no'`, 'the note saved');
        await app.key('r');
        await app.waitFor(`document.querySelector('[data-action="replay-narration"]') !== null`, 'the narration switch');
        await app.click('[data-action="replay-narration"]');
        await app.waitFor(`(document.querySelector('audio')?.readyState ?? 0) >= 2`, 'the narration’s sound', 15_000);
        // The sound begins with the replay: position 0 of the timeline is its first sample.
        const shown = await app.evaluate(`(() => {
          const el = document.querySelector('[data-action="replay-seek"]');
          const max = Number(el.max);
          el.value = ${j(String(durationMs - 1500))};
          el.dispatchEvent(new Event('input', { bubbles: true }));
          const audio = document.querySelector('audio');
          window.__plays = [];
          audio.addEventListener('play', () => window.__plays.push(audio.currentTime));
          return { max, element: audio.duration * 1000 };
        })()`);
        if (!(shown.max > durationMs + 400)) throw new Error(`the replay lasts ${shown.max} ms, the sound ${durationMs} ms: nothing after its end`);
        await app.click('[data-action="replay-play"]');
        await app.waitFor(
          `Number(document.querySelector('[data-action="replay-seek"]').value) >= ${Math.min(shown.max, durationMs + 600) - 20}`,
          'the replay past the end of the sound',
          10_000,
        );
        const plays = await app.evaluate('window.__plays');
        if (plays.length !== 1) throw new Error(`the sound was started ${plays.length} times, at ${j(plays)} s (the element says ${shown.element} ms, the note ${durationMs} ms)`);
        await app.key('r');
        await app.waitFor(`document.querySelector('.replay-bar') === null`, 'the end of the replay');
      });
    },
  },
];
