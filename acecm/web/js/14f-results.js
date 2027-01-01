/* ACECM UI - results. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* ------------------------------------------------- results, championships --
   What the server and the game wrote after a session (results.rs), and
   standings over chosen ones (championship.rs). ⚠ Every name in here was typed
   by a stranger: esc() at each HTML call site, or textContent. */
const RES = { open: '', q: '', src: '', type: '', shown: 100, ids: false };
const CH = { open: '', tab: 'drivers', ids: false };

const resLang = () => document.documentElement.lang === 'en' ? 'en-GB' : document.documentElement.lang;
const resDate = at => at ? new Date(at * 1000).toLocaleString(resLang(), { dateStyle: 'medium', timeStyle: 'short' }) : '–';
// the event is called "GP Race" or "GP Time Attack": the layout is the GP
const resTrack = s => [s.track, String(s.layout || '').replace(/\s*(Race|Time Attack)$/, '')].filter(Boolean).join(', ') || '–';
function resType(s) {
  return { race: uiText('Race'), qualifying: uiText('Qualifying'), practice: uiText('Practice'), warmup: uiText('Warm-up') }[s.type] || s.session || '–';
}
function resTime(ms) {
  if (ms == null) return '';
  const h = Math.floor(ms / 3600000), m = Math.floor(ms / 60000) % 60, s = (ms % 60000 / 1000).toFixed(3).padStart(6, '0');
  return h ? h + ':' + String(m).padStart(2, '0') + ':' + s : m + ':' + s;
}
function resGap(d) {
  if (d.laps_behind === 1) return '+' + uiText('1 lap');
  if (d.laps_behind) return '+' + uiText('{0} laps', d.laps_behind);
  return d.gap == null ? '' : '+' + (d.gap < 60000 ? (d.gap / 1000).toFixed(3) : resTime(d.gap));
}
function resPenalty(p) {
  if (p.what === 'time' && p.ms) return '+' + p.ms / 1000 + ' s';
  return { warning: uiText('Warning'), time: uiText('Time penalty'), drive_through: uiText('Drive-through'), stop_go: uiText('Stop and go'),
           dsq: uiText('Disqualified'), lap_lost: uiText('Lap not counted') }[p.what] || uiText('Other penalty');
}
function resPenalties(list) {
  const n = new Map();
  (list || []).forEach(p => { const t = resPenalty(p); n.set(t, (n.get(t) || 0) + 1); });
  return [...n].map(([t, c]) => c > 1 ? c + ' × ' + t : t).join(', ');
}
/* The column titles of a file go along: ACECM writes it in your language. */
function resWords() {
  return {
    sep: (1.5).toLocaleString(resLang()).includes(',') ? ';' : ',',
    labels: {
      pos: uiText('Place'), driver: uiText('Driver'), car: uiText('Car'), team: uiText('Team'), laps: uiText('Laps'), best: uiText('Best lap'),
      total: uiText('Total'), gap: uiText('Gap'), penalties: uiText('Penalties'), lap1: uiText('1 lap'), lapn: uiText('{0} laps'), wins: uiText('Wins'),
      off: uiText('Points taken off'), after: uiText('after {0} rounds'), points_short: uiText('Pts'), dsq_short: 'DSQ', warning: uiText('Warning'),
      drive_through: uiText('Drive-through'), stop_go: uiText('Stop and go'), dsq: uiText('Disqualified'), lap_lost: uiText('Lap not counted'), other: uiText('Other penalty'),
    },
  };
}
/* Why a file could not be read, in your language. */
function resFault(e) {
  return { 'this file is damaged or not complete': uiText('This file is damaged or not complete.'), 'this is not a results file': uiText('This is not a results file.'),
           'these results are gone': uiText('These results are gone.') }[e] || e || uiText('bad response');
}
function resSave(name, text) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([text], { type: 'application/octet-stream' }));
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 4000);
}
/* A box over the page, like ask(), for more than a question. */
function resBox(title) {
  const veil = el('div', 'pk-veil'), box = el('div', 'pk-box res-box');
  const h = el('h2', null, esc(title)), body = el('div', 'res-box-body'), foot = el('div', 'row ask-row');
  box.setAttribute('role', 'dialog');
  box.append(h, body, foot);
  veil.append(box);
  const key = e => { if (e.key === 'Escape' && !document.querySelector('.ask-veil')) { e.preventDefault(); close(); } };
  const close = () => { removeEventListener('keydown', key, true); veil.remove(); };
  addEventListener('keydown', key, true);
  veil.onclick = e => { if (e.target === veil) close(); };
  document.body.append(veil);
  return { body, foot, close };
}
const resMatch = (s, q) => !q || [s.track, s.layout, s.server, s.first, resType(s), s.file, resDate(s.at)].join(' ').toLowerCase().includes(q.toLowerCase());

async function resultsPage() {
  const d = await api('results');
  const p = $('#page');
  p.innerHTML = '';
  if (!d || !d.ok) {
    p.append(el('div', 'err', esc((d && d.error) || uiText('bad response'))));
    return;
  }
  if (RES.open && d.sessions.some(s => s.id === RES.open)) return resSession(RES.open);
  RES.open = '';
  p.append(resServers(d), resList(d));
}

/* Which servers save results. */
function resServers(d) {
  const card = el('div', 'card');
  const on = d.servers.filter(s => s.on && s.ranked && !s.post).length;
  const det = el('details');
  det.open = !on;
  det.append(el('summary', null, '<b>' + uiText('Save the results of your servers') + '</b> <span class="dim">'
    + (on ? uiText('on for {0} of {1}', on, d.servers.length) : uiText('off')) + '</span>'));
  det.append(el('div', 'tiny dim res-note',
    uiText('A server writes a file at the end of every session. EVO only does this for servers listed as Ranked, so turning it on also changes the listing. A running server needs a restart.')));
  if (!d.servers.length) {
    const b = el('button', 'sm', uiText('New server'));
    b.onclick = () => { _newServer = { write_results: true, session_type: 'RANKED' }; go('servers'); };
    det.append(el('div', 'tiny', uiText('You have no server yet.')), b);
  }
  for (const s of d.servers) {
    const l = el('label', 'ctl'), box = el('input'), t = el('span', null, esc(s.name || s.id));
    box.type = 'checkbox';
    box.checked = s.on && s.ranked;
    box.onchange = async () => {
      box.disabled = true;
      const r = await api('results/server', { id: s.id, on: box.checked });
      if (r.ok) toast(box.checked ? uiText('This server saves its results from its next start') : uiText('This server no longer saves results'));
      resultsPage();
    };
    l.append(box, t);
    const why = s.post ? uiText('sends its results to a web address, so they cannot be shown here')
      : s.on && !s.ranked ? uiText('set to save, but not listed as Ranked: EVO writes nothing')
      : s.network ? uiText('saves to a network folder, which is not read here') : '';
    if (why) t.append(el('div', 'tiny warn-text', why));
    det.append(l);
  }
  card.append(det);
  return card;
}

function resList(d) {
  const card = el('div', 'card');
  const row = el('div', 'row wrap list-head res-head');
  const q = el('input', 'grow');
  q.type = 'search';
  q.placeholder = uiText('Search track, driver, server…');
  q.value = RES.q;
  const pick = (opts, key) => {
    const s = el('select');
    opts.forEach(([v, t]) => { const o = el('option', null, esc(t)); o.value = v; o.selected = RES[key] === v; s.append(o); });
    s.onchange = () => { RES[key] = s.value; RES.shown = 100; paint(); };
    return s;
  };
  const src = pick([['', uiText('All results')], ['server', uiText('Your servers')], ['game', uiText('Sessions you drove')]], 'src');
  const type = pick([['', uiText('Every session')], ['race', uiText('Race')], ['qualifying', uiText('Qualifying')], ['practice', uiText('Practice')]], 'type');
  src.setAttribute('aria-label', uiText('All results'));
  type.setAttribute('aria-label', uiText('Every session'));
  const again = el('button', 'sm', uiText('Refresh'));
  again.onclick = () => resultsPage();
  row.append(el('h2', null, uiText('Results')), q, src, type, again);
  const body = el('div');
  card.append(row, body);
  q.oninput = () => { RES.q = q.value; RES.shown = 100; paint(); };
  function paint() {
    body.innerHTML = '';
    if (!d.sessions.length) {
      body.append(el('div', 'empty', uiText('No results yet. Turn on saving for a server above: a file appears here at the end of each session. Sessions you drive yourself are listed too.')));
      return;
    }
    const hits = d.sessions.filter(s => (!RES.src || s.source === RES.src) && (!RES.type || s.type === RES.type) && resMatch(s, RES.q));
    if (!hits.length) { body.append(el('div', 'empty', uiText('Nothing matches.'))); return; }
    const t = el('table', 'res-tbl res-list');
    t.innerHTML = '<thead><tr><th>' + [uiText('Date'), uiText('Session'), uiText('Track')].join('</th><th>') + '</th><th class="opt">' + uiText('Server')
      + '</th><th class="num">' + uiText('Drivers') + '</th><th>' + uiText('First') + '</th></tr></thead>';
    const b = el('tbody');
    hits.slice(0, RES.shown).forEach(s => {
      const tr = el('tr');
      if (s.bad) {
        tr.innerHTML = '<td>' + esc(resDate(s.at)) + '</td><td colspan="2" class="dim">' + esc(s.file) + '<div class="tiny warn-text">' + esc(resFault(s.bad)) + '</div></td><td class="opt"></td><td></td><td></td>';
        if (s.source === 'server') {
          const x = el('button', 'sm', uiText('Delete'));
          x.onclick = () => resDelete(s);
          tr.lastChild.append(x);
        }
      } else {
        tr.innerHTML = [resDate(s.at), resType(s), resTrack(s)].map(x => '<td>' + esc(x) + '</td>').join('')
          + '<td class="opt dim">' + esc(s.single ? uiText('Single player') : s.server || '–') + '</td><td class="num">' + s.count + '</td><td>' + esc(s.first || '–') + '</td>';
        tr.className = 'go';
        tr.tabIndex = 0;
        tr.onclick = () => resSession(s.id);
        tr.onkeydown = e => { if (e.key === 'Enter') resSession(s.id); };
      }
      b.append(tr);
    });
    t.append(b);
    body.append(t);
    if (hits.length > RES.shown) {
      const more = el('button', 'sm', uiText('Show more ({0})', hits.length - RES.shown));
      more.onclick = () => { RES.shown += 200; paint(); };
      body.append(more);
    }
    if (d.left_out) body.append(el('div', 'tiny dim', uiText('{0} older files are not listed.', d.left_out)));
  }
  paint();
  return card;
}

async function resDelete(s) {
  if (!await ask(uiText('Delete these results?\n\n{0}\n\nThe file is removed from this PC. Championships keep their rounds.', s.bad ? s.file : [resType(s), resTrack(s), resDate(s.at)].join(', ')), uiText('Delete'))) return;
  const r = await api('results/delete', { id: s.id });
  if (r.ok) toast(uiText('Deleted'));
  RES.open = '';
  resultsPage();
}

/* One session. */
async function resSession(id) {
  const [r, ch] = await Promise.all([api('results/session?id=' + encodeURIComponent(id)), api('championships')]);
  const p = $('#page');
  if (_wanted !== 'results') return;
  p.innerHTML = '';
  p.scrollTop = 0;
  RES.open = id;
  const back = el('button', 'sm', uiText('All results'));
  back.onclick = () => { RES.open = ''; resultsPage(); };
  const card = el('div', 'card');
  p.append(card);
  if (!r.ok) {
    card.append(back, el('div', 'err', esc(resFault(r.error))));
    return;
  }
  const s = r.session, race = s.type === 'race';
  const head = el('div', 'row wrap list-head res-head');
  head.append(back, el('h2', 'grow', esc(resType(s) + ' · ' + resTrack(s))));
  const facts = el('div');   // (in a box of its own: a card's own small text is cut after two lines)
  facts.append(el('div', 'tiny dim meta', [resDate(s.at), s.single ? uiText('Single player') : s.server, uiText('{0} drivers', s.drivers.length)]
    .filter(Boolean).map(x => '<span>' + esc(x) + '</span>').join('')));
  card.append(head, facts);

  const acts = el('div', 'row wrap res-acts');
  for (const kind of ['csv', 'json']) {
    const b = el('button', 'sm', uiText('Save as .{0}', kind));
    b.onclick = async () => {
      const x = await api('results/export', { id, kind, ids: RES.ids, ...resWords() });
      if (x.ok) resSave(x.name, x.text);
    };
    acts.append(b);
  }
  acts.append(resIds(RES));
  const add = el('select');
  add.setAttribute('aria-label', uiText('Add to a championship'));
  [['', uiText('Add to a championship')], ...(ch.list || []).filter(c => !c.bad).map(c => [c.id, c.name]), ['new', uiText('New championship')]]
    .forEach(([v, t]) => { const o = el('option', null, esc(t)); o.value = v; add.append(o); });
  add.onchange = async () => {
    const to = add.value;
    add.value = '';
    if (!to) return;
    if (await chAdd(to === 'new' ? '' : to, [s])) go('championships');
  };
  acts.append(el('div', 'grow'), add);
  if (s.source === 'server') {
    const x = el('button', 'sm', uiText('Delete'));
    x.onclick = () => resDelete(s);
    acts.append(x);
  }
  card.append(acts);

  if (!s.drivers.length) card.append(el('div', 'empty', uiText('Nobody is in these results.')));
  else {
    const teams = s.drivers.some(d => d.team);
    const wrap = el('div', 'res-scroll'), t = el('table', 'res-tbl');
    const cols = [['num', '#'], ['', uiText('Driver')], ['', uiText('Car')], ...(teams ? [['', uiText('Team')]] : []), ['num', uiText('Laps')], ['num', uiText('Best lap')],
      ...(race ? [['num', uiText('Total')]] : []), ['num', uiText('Gap')], ['', uiText('Penalties')]];
    t.innerHTML = '<thead><tr>' + cols.map(([c, x]) => '<th class="' + c + '">' + x + '</th>').join('') + '</tr></thead><tbody>'
      + s.drivers.map(d => '<tr><td class="num">' + d.pos + '</td><td><b>' + esc(d.name || '–') + '</b></td><td>' + esc(d.car || '–') + (d.number ? ' <span class="dim">#' + d.number + '</span>' : '') + '</td>'
        + (teams ? '<td>' + esc(d.team || '–') + '</td>' : '') + '<td class="num">' + (d.laps ?? '–') + '</td><td class="num' + (d.fastest ? ' res-fast" title="' + esc(uiText('Fastest lap')) : '') + '">' + (resTime(d.best) || '–') + '</td>'
        + (race ? '<td class="num">' + (resTime(d.total) || '–') + '</td>' : '') + '<td class="num">' + esc(d.pos === 1 ? '' : resGap(d) || '–') + '</td><td>' + esc(resPenalties(d.penalties)) + '</td></tr>').join('') + '</tbody>';
    wrap.append(t);
    card.append(wrap);
  }
  card.append(el('div', 'tiny dim res-note', esc(s.file)));
}

function resIds(state) {
  const l = el('label', 'ctl res-ids'), c = el('input');
  c.type = 'checkbox';
  c.checked = state.ids;
  c.onchange = () => { state.ids = c.checked; };
  l.title = uiText('The account numbers of the players. Leave it off for a file you pass on.');
  l.append(c, el('span', null, uiText('with player ids')));
  return l;
}

/* ------------------------------------------------------- championships --- */
const CH_TABLES = ['25-18-15-12-10-8-6-4-2-1', '10-8-6-5-4-3-2-1', '20-17-15-13-11-10-9-8-7-6-5-4-3-2-1'];
const chNum = n => Number(n || 0).toLocaleString(resLang(), { maximumFractionDigits: 2 });
const chPoints = s => (String(s).match(/\d+(\.\d+)?/g) || []).slice(0, 100).map(Number);
// what is sent back: the page's copy of a championship without its results
const chBody = c => ({ id: c.id, name: c.name, points: c.points, pole: c.pole, best_lap: c.best_lap, drop: c.drop, teams: c.teams, fixes: c.fixes,
                       rounds: c.rounds.map(r => ({ session: r.session, name: r.name, quali: r.quali })) });

/* The qualifying that belongs to a race: the last one before it, on the same
   server and track, at most three hours earlier. */
function chQualiFor(race, sessions) {
  return sessions.filter(s => s.type === 'qualifying' && s.source === race.source && s.track === race.track && (s.server || '') === (race.server || '')
    && s.at <= race.at && race.at - s.at < 10800).sort((a, b) => b.at - a.at)[0];
}

/* Sessions into a championship ('' makes one); true when they are in. */
async function chAdd(id, add) {
  const [all, one] = await Promise.all([api('results'), id ? api('championships/one?id=' + id) : null]);
  if (one && !one.ok) return false;
  const c = one ? chBody(one.championship) : { name: uiText('New championship'), points: chPoints(CH_TABLES[0]), pole: 0, best_lap: 0, drop: 0, rounds: [], teams: {}, fixes: [] };
  const at = Object.fromEntries([...(one ? one.championship.rounds.map(r => [r.session, r.at]) : []), ...add.map(s => [s.id, s.at])]);
  for (const s of [...add].sort((a, b) => a.at - b.at)) {
    if (c.rounds.some(r => r.session === s.id)) { toast(uiText('These results are a round of it already'), true); continue; }
    const q = s.type === 'race' && chQualiFor(s, (all && all.sessions) || []);
    // by date, without touching an order made by hand
    const i = c.rounds.findIndex(r => at[r.session] > s.at);
    c.rounds.splice(i < 0 ? c.rounds.length : i, 0, { session: s.id, name: '', quali: q ? q.id : '' });
  }
  const r = await api('championships/save', c);
  if (r.ok) CH.open = r.championship.id;
  return !!r.ok;
}

async function championshipsPage() {
  const d = await api('championships');
  const p = $('#page');
  p.innerHTML = '';
  if (!d || !d.ok) {
    p.append(el('div', 'err', esc((d && d.error) || uiText('bad response'))));
    return;
  }
  if (CH.open && d.list.some(c => c.id === CH.open && !c.bad)) return chOpen(CH.open);
  CH.open = '';
  const card = el('div', 'card'), head = el('div', 'row list-head'), t = el('div', 'grow');
  t.append(el('h2', null, uiText('Championships')), el('div', 'tiny dim', uiText('Choose results as rounds, set the points, and share the standings.')));
  const add = el('button', 'primary', uiText('New championship'));
  add.onclick = async () => { if (await chAdd('', [])) championshipsPage(); };
  head.append(t, add);
  card.append(head);
  if (!d.list.length) card.append(el('div', 'empty', uiText('No championships yet. New championship starts one; its rounds come from the Results page.')));
  else {
    const tb = el('table', 'res-tbl res-list'), b = el('tbody');
    tb.innerHTML = '<thead><tr><th>' + uiText('Name') + '</th><th class="num">' + uiText('Rounds') + '</th><th class="num">' + uiText('Drivers') + '</th><th>' + uiText('Leader') + '</th></tr></thead>';
    for (const c of d.list) {
      const tr = el('tr', c.bad ? null : 'go');
      tr.innerHTML = '<td><b>' + esc(c.name || '–') + '</b></td>' + (c.bad ? '<td colspan="3" class="warn-text">' + esc(resFault(c.bad)) + '</td>'
        : '<td class="num">' + c.rounds + '</td><td class="num">' + c.drivers + '</td><td>' + (c.leader ? esc(c.leader) + ' <span class="dim">' + chNum(c.total) + '</span>' : '–') + '</td>');
      if (!c.bad) {
        tr.tabIndex = 0;
        tr.onclick = () => chOpen(c.id);
        tr.onkeydown = e => { if (e.key === 'Enter') chOpen(c.id); };
      }
      b.append(tr);
    }
    tb.append(b);
    card.append(tb);
  }
  p.append(card);
}

async function chOpen(id) {
  const [r, all] = await Promise.all([api('championships/one?id=' + id), api('results')]);
  const p = $('#page');
  if (_wanted !== 'championships') return;
  if (!r.ok) return;
  p.innerHTML = '';
  p.scrollTop = 0;
  CH.open = id;
  const sessions = ((all && all.sessions) || []).filter(s => !s.bad);
  let c = r.championship, st = r.standings;
  const top = el('div', 'card'), mid = el('div', 'card'), low = el('div', 'card');
  p.append(top, mid, low);
  // one save at a time, in the order they were made
  let queue = Promise.resolve();
  const save = change => {
    queue = queue.then(async () => {
      const b = chBody(c);
      change(b);
      const x = await api('championships/save', b);
      if (x.ok) { c = x.championship; st = x.standings; }
      standings();
      rounds();
    });
    return queue;
  };

  // ---- the standings
  function standings() {
    top.innerHTML = '';
    const head = el('div', 'row wrap list-head res-head'), back = el('button', 'sm', uiText('All championships'));
    back.onclick = () => { CH.open = ''; championshipsPage(); };
    head.append(back, el('h2', 'grow', esc(c.name || '–')));
    const seg = el('div', 'seg');
    [['drivers', uiText('Drivers')], ['cars', uiText('Cars')], ['teams', uiText('Teams')]].forEach(([k, t]) => {
      const b = el('button', CH.tab === k ? 'primary' : null, t);
      b.onclick = () => { CH.tab = k; standings(); };
      seg.append(b);
    });
    head.append(seg);
    top.append(head);
    const rows = st[CH.tab] || [], drivers = CH.tab === 'drivers';
    if (!rows.length) {
      top.append(el('div', 'empty', c.rounds.length ? uiText('No teams yet: type them into the table of drivers.') : uiText('No rounds yet. Add one below.')));
      return;
    }
    const wrap = el('div', 'res-scroll'), t = el('table', 'res-tbl res-stand');
    t.innerHTML = '<thead><tr><th class="num">#</th><th>' + (drivers ? uiText('Driver') : CH.tab === 'cars' ? uiText('Car') : uiText('Team')) + '</th>' + (drivers ? '<th>' + uiText('Team') + '</th>' : '')
      + c.rounds.map((r, i) => '<th class="num" title="' + esc((r.name || resTrack(r)) + ', ' + resDate(r.at)) + '">' + (i + 1) + '</th>').join('')
      + '<th class="num">' + uiText('Total') + '</th></tr></thead>';
    const b = el('tbody');
    const teams = el('datalist');
    teams.id = 'ch-teams';
    [...new Set(st.drivers.map(d => d.team).filter(Boolean))].forEach(n => { const o = el('option'); o.value = n; teams.append(o); });
    for (const d of rows) {
      const tr = el('tr');
      tr.innerHTML = '<td class="num">' + d.rank + '</td><td><b>' + esc(d.name || '–') + '</b>' + (drivers ? '<div class="tiny dim">' + esc(d.car || '') + '</div>' : '') + '</td>';
      if (drivers) {
        const td = el('td'), inp = el('input', 'res-team');
        inp.value = d.team;
        inp.placeholder = '–';
        inp.setAttribute('list', 'ch-teams');
        inp.setAttribute('aria-label', uiText('Team') + ': ' + d.name);
        inp.onchange = () => save(x => { x.teams = { ...x.teams, [d.id]: inp.value.trim() }; });
        td.append(inp);
        tr.append(td);
      }
      d.rounds.forEach((x, i) => {
        const td = el('td', 'num');
        if (!drivers) { td.textContent = chNum(x.points); tr.append(td); return; }
        if (x.missed) { td.append(el('span', 'dim', '–')); tr.append(td); return; }
        const fix = el('button', 'res-cell' + (x.dropped ? ' dropped' : '') + (x.dsq ? ' dsq' : ''));
        fix.textContent = x.dsq ? 'DSQ' : chNum(x.points);
        if (x.off) fix.append(el('small', null, ' −' + chNum(x.off)));
        fix.title = [x.pos ? uiText('Place') + ' ' + x.pos : '', x.pole ? uiText('Pole position') : '', x.best ? uiText('Fastest lap') : '', x.dropped ? uiText('dropped') : '', x.note].filter(Boolean).join(', ');
        fix.onclick = () => correct(d, i, x);
        td.append(fix);
        tr.append(td);
      });
      tr.append(el('td', 'num', '<b>' + chNum(d.total) + '</b>'));
      b.append(tr);
    }
    t.append(b);
    wrap.append(t, teams);
    top.append(wrap);
    top.append(el('div', 'tiny dim res-note', drivers
      ? uiText('Click the points of a round to correct them. On a tie, more wins count, then more second places. Without a full lap there are no points.')
      : uiText('The points of all drivers together; no rounds are dropped here.')));
    const acts = el('div', 'row wrap res-acts');
    const csv = el('button', 'sm', uiText('Save as .{0}', 'csv')), copy = el('button', 'sm', uiText('Copy for Discord'));
    const share = kind => api('championships/share', { id: c.id, kind, table: CH.tab, ids: CH.ids, ...resWords() });
    csv.onclick = async () => { const x = await share('csv'); if (x.ok) resSave(x.name, x.text); };
    copy.onclick = async () => { const x = await share('text'); if (x.ok) chCopy(x.blocks); };
    acts.append(csv, copy);
    if (drivers) acts.append(resIds(CH));
    top.append(acts);
  }

  function correct(d, i, x) {
    const key = c.rounds[i].session, was = c.fixes.find(f => f.round === key && f.driver === d.id) || {};
    const box = resBox(d.name + ', ' + uiText('round {0}', i + 1));
    const l = el('label', 'ctl'), dsq = el('input');
    dsq.type = 'checkbox';
    dsq.checked = x.dsq;
    l.append(dsq, el('span', null, uiText('Disqualified') + '<div class="tiny dim">' + uiText('No points for this round, and the drivers behind move up. It cannot be dropped.') + '</div>'));
    const o = el('label', 'f', '<span>' + uiText('Points taken off') + '</span>'), off = el('input');
    off.type = 'number'; off.step = 'any'; off.value = was.off || 0;
    o.append(off);
    const n = el('label', 'f', '<span>' + uiText('Why (optional)') + '</span>'), note = el('input');
    note.maxLength = 120; note.value = was.note || '';
    n.append(note);
    box.body.append(l, o, n);
    const no = el('button', 'sm', uiText('Cancel')), ok = el('button', 'sm primary', uiText('Save'));
    no.onclick = box.close;
    ok.onclick = () => {
      box.close();
      save(b => {
        b.fixes = b.fixes.filter(f => !(f.round === key && f.driver === d.id));
        // (untouched: what the results say goes on counting)
        b.fixes.push({ round: key, driver: d.id, dsq: dsq.checked !== x.dsq ? dsq.checked : was.dsq ?? null, off: Number(off.value) || 0, note: note.value });
      });
    };
    box.foot.append(no, ok);
    dsq.focus();
  }

  // ---- the rounds
  function rounds() {
    mid.innerHTML = '';
    const head = el('div', 'row wrap list-head res-head'), add = el('button', 'primary sm', uiText('Add rounds'));
    add.onclick = pick;
    head.append(el('h2', 'grow', uiText('Rounds')), add);
    mid.append(head);
    if (!c.rounds.length) { mid.append(el('div', 'empty', uiText('Add the results that count. ACECM keeps a copy in the championship, so the files may go later.'))); return; }
    const wrap = el('div', 'res-scroll'), t = el('table', 'res-tbl'), b = el('tbody');
    t.innerHTML = '<thead><tr><th class="num">#</th><th>' + uiText('Name') + '</th><th>' + uiText('Results') + '</th><th>' + uiText('Pole position from') + '</th><th></th></tr></thead>';
    c.rounds.forEach((r, i) => {
      const tr = el('tr');
      const name = el('input');
      name.value = r.name;
      name.placeholder = r.track || '';
      name.maxLength = 60;
      name.setAttribute('aria-label', uiText('Name'));
      name.onchange = () => save(x => { x.rounds[i].name = name.value; });
      const q = el('select'), no = el('option', null, uiText('nothing'));
      no.value = '';
      q.append(no);
      q.setAttribute('aria-label', uiText('Pole position from'));
      const quali = sessions.filter(s => s.type === 'qualifying' && s.track === r.track && Math.abs(s.at - r.at) < 7 * 86400);
      quali.forEach(s => { const op = el('option', null, esc(resDate(s.at))); op.value = s.id; q.append(op); });
      if (r.quali && !quali.some(s => s.id === r.quali)) { const op = el('option', null, uiText('a file that is gone')); op.value = r.quali; q.append(op); }
      q.value = r.quali || '';
      q.onchange = () => save(x => { x.rounds[i].quali = q.value; });
      const btn = (t, label, fn, off) => { const y = el('button', 'sm', t); y.title = label; y.setAttribute('aria-label', label); y.disabled = off; y.onclick = fn; return y; };
      const move = by => save(x => { const [m] = x.rounds.splice(i, 1); x.rounds.splice(i + by, 0, m); });
      const end = el('div', 'row res-end');
      end.append(btn('↑', uiText('Earlier'), () => move(-1), i === 0), btn('↓', uiText('Later'), () => move(1), i === c.rounds.length - 1),
        btn(uiText('Remove'), uiText('Remove'), async () => {
          if (r.gone && !await ask(uiText('Take this round out?\n\nIts file is gone, so it cannot be added again.'), uiText('Remove'))) return;
          save(x => { x.rounds.splice(i, 1); });
        }, false));
      const cells = [el('td', 'num', String(i + 1)), el('td'), el('td', null, esc(resType(r) + ', ' + resDate(r.at)) + '<div class="tiny dim">' + esc([resTrack(r), r.server, uiText('{0} drivers', r.count)].filter(Boolean).join(' · '))
        + (r.gone ? ' · ' + uiText('file gone, the copy counts') : '') + '</div>'), el('td'), el('td')];
      cells[1].append(name);
      cells[3].append(q);
      cells[4].append(end);
      tr.append(...cells);
      b.append(tr);
    });
    t.append(b);
    wrap.append(t);
    mid.append(wrap);
  }

  function pick() {
    const box = resBox(uiText('Add rounds'));
    const q = el('input');
    q.type = 'search';
    q.placeholder = uiText('Search track, driver, server…');
    const races = el('label', 'ctl'), only = el('input');
    only.type = 'checkbox';
    only.checked = sessions.some(s => s.type === 'race');
    races.append(only, el('span', null, uiText('Races only')));
    const list = el('div', 'list'), chosen = new Map();
    const ok = el('button', 'sm primary', uiText('Add')), no = el('button', 'sm', uiText('Cancel'));
    const paint = () => {
      list.innerHTML = '';
      const hits = sessions.filter(s => (!only.checked || s.type === 'race') && resMatch(s, q.value) && !c.rounds.some(r => r.session === s.id));
      hits.slice(0, 200).forEach(s => {
        const l = el('label', 'chk'), i = el('input');
        i.type = 'checkbox';
        i.checked = chosen.has(s.id);
        i.onchange = () => { if (i.checked) chosen.set(s.id, s); else chosen.delete(s.id); ok.disabled = !chosen.size; };
        l.append(i, el('span', 'name', esc([resDate(s.at), resType(s), resTrack(s), s.server].filter(Boolean).join(' · '))), el('span', 'dim', uiText('{0} drivers', s.count)));
        list.append(l);
      });
      if (!hits.length) list.append(el('div', 'empty', sessions.length ? uiText('Nothing matches.') : uiText('There are no results yet. The Results page says how to get them.')));
    };
    q.oninput = paint;
    only.onchange = paint;
    ok.disabled = true;
    no.onclick = box.close;
    ok.onclick = async () => { ok.disabled = true; box.close(); await queue; if (await chAdd(c.id, [...chosen.values()])) chOpen(c.id); };
    box.body.append(q, races, list);
    box.foot.append(no, ok);
    paint();
    q.focus();
  }

  // ---- the rules
  function rules() {
    low.innerHTML = '<h2>' + uiText('Name and points') + '</h2>';
    const g = el('div', 'grid g2');
    const field = (label, inp, note) => { const l = el('label', 'f', '<span>' + label + '</span>'); l.append(inp); if (note) l.append(el('div', 'tiny dim', note)); g.append(l); return inp; };
    const name = field(uiText('Name'), el('input'));
    name.maxLength = 80;
    name.value = c.name;
    name.onchange = () => save(x => { x.name = name.value.trim() || uiText('New championship'); });
    const text = () => c.points.join('-');
    const preset = field(uiText('Points'), el('select'));
    [...CH_TABLES.map(t => [t, t]), ['', uiText('your own')]].forEach(([v, t]) => { const o = el('option', null, esc(t)); o.value = v; preset.append(o); });
    const own = field(uiText('Points for 1st, 2nd, 3rd…'), el('input'), uiText('with a dash or a space between them'));
    const show = () => { own.value = text(); preset.value = CH_TABLES.includes(text()) ? text() : ''; };
    preset.onchange = () => { if (preset.value) save(x => { x.points = chPoints(preset.value); }).then(show); else own.focus(); };
    own.onchange = () => save(x => { x.points = chPoints(own.value); }).then(show);
    show();
    const num = (label, key, note, step) => {
      const i = field(label, el('input'), note);
      i.type = 'number'; i.min = 0; i.step = step; i.value = c[key];
      i.onchange = () => save(x => { x[key] = Number(i.value) || 0; });
    };
    num(uiText('Extra points for pole position'), 'pole', uiText('needs the results of the qualifying, chosen per round'), 'any');
    num(uiText('Extra points for the fastest lap'), 'best_lap', uiText('in a race, among those who get points'), 'any');
    num(uiText('Rounds to drop'), 'drop', uiText('the worst ones of each driver do not count; a missed round is the worst'), 1);
    low.append(g);
    const rm = el('button', 'sm', uiText('Delete'));
    rm.onclick = async () => {
      if (!await ask(uiText('Delete the championship "{0}"?\n\nThe results files stay.', c.name), uiText('Delete'))) return;
      const x = await api('championships/delete', { id: c.id });
      if (x.ok) toast(uiText('Deleted'));
      CH.open = '';
      championshipsPage();
    };
    low.append(rm);
  }
  standings();
  rounds();
  rules();
}

/* The table on the clipboard. Discord takes 2000 characters at a time, so a
   long one goes in parts; without a clipboard the text is there to mark. */
async function chCopy(blocks) {
  const put = async t => { try { await navigator.clipboard.writeText(t); toast(uiText('Copied: paste it into Discord')); return true; } catch (e) { return false; } };
  if (blocks.length === 1 && await put(blocks[0])) return;
  const box = resBox(uiText('Copy for Discord'));
  if (blocks.length > 1) box.body.append(el('div', 'tiny dim', uiText('Discord takes 2000 characters in one message, so this goes in {0} parts.', blocks.length)));
  blocks.forEach((t, i) => {
    const pre = el('pre', 'log res-part', esc(t));
    box.body.append(pre);
    if (blocks.length > 1) {
      const b = el('button', 'sm', uiText('Copy part {0}', i + 1));
      b.onclick = () => put(t);
      box.body.append(b);
    }
  });
  const ok = el('button', 'sm primary', uiText('Close'));
  ok.onclick = box.close;
  box.foot.append(ok);
}
