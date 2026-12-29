// Texts of the pages that a language does not have yet (they show in English).
//   node tools/check_locales.mjs            lists them
//   node tools/check_locales.mjs --strict   and fails: before a release
// Only texts written out in uiText('...') are seen, not uiText(variable).
import fs from 'fs';
import path from 'path';

const web = path.join(import.meta.dirname, '..', 'acecm', 'web');
const texts = new Map();
for (const f of fs.readdirSync(path.join(web, 'js')).filter(f => f.endsWith('.js'))) {
  const src = fs.readFileSync(path.join(web, 'js', f), 'utf8');
  for (const m of src.matchAll(/uiText\(\s*('(?:[^'\\\r\n]|\\.)*'|"(?:[^"\\\r\n]|\\.)*")/g)) {
    texts.set(Function('return ' + m[1])(), f);
  }
}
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
console.log(missing ? 'languages: some texts will show in English' : `languages: all ${texts.size} texts translated`);
process.exit(missing && process.argv.includes('--strict') ? 1 : 0);
