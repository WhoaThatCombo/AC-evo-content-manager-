// Texts of the pages that a language does not have yet (they show in English).
//   node tools/check_locales.mjs            lists them
//   node tools/check_locales.mjs --strict   and fails: before a release
// Only texts written out in uiText('...') are seen, not uiText(variable); those
// of the game's settings are taken from their tables in 11b-gamecatalog.js.
import fs from 'fs';
import path from 'path';
import vm from 'vm';

const web = path.join(import.meta.dirname, '..', 'acecm', 'web');
const texts = new Map();
for (const f of fs.readdirSync(path.join(web, 'js')).filter(f => f.endsWith('.js'))) {
  const src = fs.readFileSync(path.join(web, 'js', f), 'utf8');
  for (const m of src.matchAll(/uiText\(\s*('(?:[^'\\\r\n]|\\.)*'|"(?:[^"\\\r\n]|\\.)*")/g)) {
    texts.set(Function('return ' + m[1])(), f);
  }
}
const CAT = '11b-gamecatalog.js';
const tables = vm.runInNewContext(fs.readFileSync(path.join(web, 'js', CAT), 'utf8')
  + ';[GS_WORDS, GS_CATALOG, GS_CAR_SEAT, GS_CAR_SIDE, GS_CAR_MIRROR, GS_CAR_EYE, GS_CAR_TILT, GS_AIDS, GS_NAMES, GS_ACTIONS, GS_KEYS, GS_PAD, GS_PAD_AXES]');
const SHOWN = new Set(['label', 'head', 'note', 'n', 'd']);   // the rest of an entry is no text (ids, paths, search words)
(function walk(x, key, entry) {
  if (typeof x === 'string') { if (x && (!entry || SHOWN.has(key))) texts.set(x, CAT); return; }
  if (x === null || typeof x !== 'object') return;
  const isEntry = !Array.isArray(x) && ('n' in x || 'label' in x || 'head' in x);
  for (const [k, v] of Object.entries(x)) if (k !== 'has') walk(v, k, isEntry);
})(tables, '', false);
let missing = 0;
for (const f of fs.readdirSync(path.join(web, 'locales')).filter(f => f.endsWith('.js'))) {
  const lang = f.slice(0, -3);
  const src = fs.readFileSync(path.join(web, 'locales', f), 'utf8').trim();
  const has = JSON.parse(src.slice(src.indexOf('{'), src.lastIndexOf('}') + 1));
  const gone = [...texts].filter(([t]) => !Object.hasOwn(has, t));
  missing += gone.length;
  if (gone.length) console.log(`${lang}: ${gone.length} not translated`);
  if (gone.length && lang === 'de') gone.forEach(([t, file]) => console.log(`   ${file}: ${JSON.stringify(t)}`));
}
// The errors of a failed start come from the app in English and are looked up
// by their exact words (driveFaultText in 01-core.js)
const read = (...p) => fs.readFileSync(path.join(web, '..', '..', ...p), 'utf8');
const core = read('acecm', 'web', 'js', '01-core.js');
const faults = new Set([...read('native', 'src', 'drive.rs').matchAll(/"(the game closed before [^"]+)"/g)].map(m => m[1]));
const advice = read('native', 'src', 'launch.rs').match(/then_some\("(OptiScaler (?:[^"\\]|\\.)*)"\)/)?.[1].replaceAll('\\"', '"');
const lost = [...faults].filter(f => !core.includes(`case '${f}':`));
if (!advice || !core.includes(advice)) lost.push('the OptiScaler advice of launch.rs');
if (!faults.size) lost.push('no error of a failed start found in drive.rs');
lost.forEach(t => console.log(`driveFaultText does not know: ${t}`));
missing += lost.length;
console.log(missing ? 'languages: some texts will show in English' : `languages: all ${texts.size} texts translated`);
process.exit(missing && process.argv.includes('--strict') ? 1 : 0);
