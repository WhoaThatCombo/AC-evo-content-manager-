/* ACECM UI - shared. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* ------------------------------------------------------------- shared -- */
/* PRACTICE / SCATTERED_CLOUDS -> Practice / Scattered clouds: the game's
   enum names, read as words. Anything already mixed-case is left alone. */
function enumLabel(s) {
  s = String(s);
  if (s !== s.toUpperCase()) return uiText(s.replace(/_/g, ' '));
  const w = s.replace(/_/g, ' ').toLowerCase();
  if (s === 'BOTH') return uiText('Ranked and unranked');
  // GREEN here describes a low-grip track, not the theme colour.
  const key = w === 'green' ? 'green track' : w;
  return Object.hasOwn(uiStrings, key) ? uiText(key) : w.charAt(0).toUpperCase() + w.slice(1);
}

/* ---- what needs attention ----------------------------------------------
   The one thing the dashboard did that nothing else did: say what is wrong.
   It lived on a page nobody landed on, so a broken server dir or an occupied
   port stayed invisible until you went looking. It is now a strip under the
   header on EVERY page - silent when there is nothing to say. */
let _attnKey = '';
async function refreshAttention() {
  const host = $('#attention');
  if (!host) return;
  const ov = await api('overview');
  // ⚠ PROBLEMS only. `attention` also carries level:"info" tips, and this
  // strip is on every page permanently - a standing tip rendered as a box
  // would be a warning that never goes away, which is how people learn to
  // ignore the strip entirely. Info items are explanatory, not actionable.
  const att = ((ov && ov.attention) || []).filter(a => a.level !== 'info');
  const key = JSON.stringify(att.map(a => [a.level, a.what, a.do]));
  if (key === _attnKey) return;          // nothing changed - leave the DOM be
  _attnKey = key;
  host.innerHTML = '';
  att.forEach(a => {
    const box = el('div', a.level === 'bad' ? 'err' : 'warn');
    box.innerHTML = '<b>' + esc(uiText(a.what)) + '</b> ' + esc(uiText(a.do));
    host.append(box);
  });
}
