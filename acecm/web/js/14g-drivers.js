/* ACECM UI - drivers. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* ------------------------------------------------- who may join --
   Who was on your servers, the bans and the allow list (drivers.rs).
   ⚠ Every name in here was typed by a stranger: esc() at each HTML call site,
   or textContent. */
const DRV = { q: '', server: '', shown: 50 };

const drvName = e => e.name || uiText('no name');
function drvServer(d, id) {
  if (!id) return uiText('All your servers');
  const s = d.servers.find(x => x.id === id);
  return s ? s.name || s.id : uiText('a deleted server');
}
const drvOn = (d, id) => d.servers.flatMap(s => s.online.filter(o => o.id === id).map(o => ({ ...o, server: s })));
const drvListed = (list, id) => list.filter(e => e.id === id);

async function driversPage() {
  const d = await api('drivers');
  if (_wanted !== 'drivers') return;
  const p = $('#page');
  p.innerHTML = '';
  if (!d || !d.ok) {
    p.append(el('div', 'err', esc((d && d.error) || uiText('bad response'))));
    return;
  }
  if (DRV.server && !d.servers.some(s => s.id === DRV.server)) DRV.server = '';
  const old = d.servers.filter(s => s.pending);
  if (old.length) p.append(el('div', 'warn', esc(uiText('Still running with the old lists: {0}. EVO reads them only when a server starts.', old.map(s => s.name || s.id).join(', ')))));
  p.append(drvSeen(d), drvBans(d), drvAllow(d));
}

/* Who was here. */
function drvSeen(d) {
  const card = el('div', 'card');
  const row = el('div', 'row wrap list-head res-head');
  const q = el('input', 'grow');
  q.type = 'search';
  q.placeholder = uiText('Search name or Steam ID…');
  q.value = DRV.q;
  const sel = drvPickServer(d, DRV.server, uiText('All your servers'));
  sel.onchange = () => { DRV.server = sel.value; DRV.shown = 50; paint(); };
  const again = el('button', 'sm', uiText('Refresh'));
  again.onclick = () => driversPage();
  row.append(el('h2', null, uiText('Drivers')), q, sel, again);
  const body = el('div');
  card.append(row, body);
  q.oninput = () => { DRV.q = q.value; DRV.shown = 50; paint(); };
  function paint() {
    body.innerHTML = '';
    const now = new Set(d.servers.filter(s => !DRV.server || s.id === DRV.server).flatMap(s => s.online.map(o => o.id)));
    const all = d.seen.filter(s => !DRV.server || s.server === DRV.server || now.has(s.id)).sort((a, b) => now.has(b.id) - now.has(a.id) || b.at - a.at);
    if (!all.length) {
      body.append(el('div', 'empty', uiText('Nobody yet. Who joins one of your servers shows up here.')));
      return;
    }
    const want = DRV.q.trim().toLowerCase();
    const hits = all.filter(s => !want || (s.name + ' ' + s.id).toLowerCase().includes(want));
    if (!hits.length) { body.append(el('div', 'empty', uiText('Nothing matches.'))); return; }
    const t = el('table', 'res-tbl drv-tbl');
    t.innerHTML = '<thead><tr><th>' + uiText('Driver') + '</th><th>' + uiText('Last here') + '</th><th class="opt">' + uiText('Server') + '</th><th></th></tr></thead>';
    const b = el('tbody');
    hits.slice(0, DRV.shown).forEach(s => {
      const here = drvOn(d, s.id)[0], bans = drvListed(d.bans, s.id), ok = drvListed(d.allow, s.id);
      const tr = el('tr');
      tr.innerHTML = '<td>' + esc(drvName(s)) + ' <span class="tiny dim drv-id">' + esc(s.id) + '</span></td><td>'
        + (here ? '<span class="pill on"><i class="dot"></i>' + esc(uiText('there now, car {0}', here.number)) + '</span>' : esc(resDate(s.at)))
        + '</td><td class="opt dim">' + esc(here ? here.server.name : s.server ? drvServer(d, s.server) : '–') + '</td><td></td>';
      const acts = el('div', 'row res-end');
      if (bans.length) acts.append(el('span', 'tiny warn-text', uiText('Banned')));
      else {
        const x = el('button', 'sm', uiText('Ban'));
        x.onclick = () => drvBan(d, [s]);
        acts.append(x);
      }
      if (ok.length) acts.append(el('span', 'tiny dim', uiText('on the allow list')));
      else if (!bans.length) {
        const y = el('button', 'sm', uiText('Allow'));
        y.onclick = () => drvAdd(d, 'allow', [s]);
        acts.append(y);
      }
      if (here && bans.length) {
        const z = el('button', 'sm', uiText('Send off now'));
        z.onclick = () => drvNow(s, here);
        acts.append(z);
      }
      tr.lastChild.append(acts);
      b.append(tr);
    });
    t.append(b);
    body.append(t);
    if (hits.length > DRV.shown) {
      const more = el('button', 'sm', uiText('Show more ({0})', hits.length - DRV.shown));
      more.onclick = () => { DRV.shown += 200; paint(); };
      body.append(more);
    }
  }
  paint();
  const foot = el('div', 'row wrap drv-foot');
  const wipe = el('button', 'sm', uiText('Forget these drivers'));
  wipe.onclick = async () => {
    if (!await ask(uiText('Forget who was on your servers?\n\nThe bans and the allow list stay.'), uiText('Forget these drivers'))) return;
    if ((await api('drivers/forget', {})).ok) toast(uiText('Deleted'));
    driversPage();
  };
  foot.append(el('span', 'tiny dim grow', uiText('From the logs of your servers and their saved results. It stays on this PC.')));
  if (d.seen.length) foot.append(wipe);
  card.append(foot);
  return card;
}

function drvPickServer(d, value, all) {
  const s = el('select');
  [['', all], ...d.servers.map(x => [x.id, x.name || x.id])].forEach(([v, t]) => { const o = el('option', null, esc(t)); o.value = v; o.selected = v === value; s.append(o); });
  s.setAttribute('aria-label', uiText('Server'));
  return s;
}

/* One of the two lists, as a table. */
function drvTable(d, which, list, off) {
  const t = el('table', 'res-tbl drv-tbl'), b = el('tbody');
  t.innerHTML = '<thead><tr><th>' + uiText('Driver') + '</th><th>' + uiText('Date') + '</th><th class="opt">' + uiText('Server') + '</th><th></th></tr></thead>';
  [...list].sort((x, y) => y.at - x.at).forEach(e => {
    const tr = el('tr');
    const tried = Math.max(0, ...d.servers.map(s => (s.refused || {})[e.id] || 0));
    tr.innerHTML = '<td>' + esc(drvName(e)) + ' <span class="tiny dim drv-id">' + esc(e.id) + '</span>'
      + (e.note ? '<div class="tiny dim">' + esc(e.note) + '</div>' : '')
      + (tried ? '<div class="tiny warn-text">' + esc(uiText('tried to join on {0}', resDate(tried))) + '</div>' : '')
      + '</td><td>' + esc(resDate(e.at)) + '</td><td class="opt dim">' + esc(drvServer(d, e.server)) + '</td><td></td>';
    const acts = el('div', 'row res-end'), x = el('button', 'sm', off);
    x.onclick = async () => {
      x.disabled = true;
      if ((await api('drivers/remove', { list: which, id: e.id, server: e.server })).ok) toast(uiText('Saved'));
      driversPage();
    };
    acts.append(x);
    tr.lastChild.append(acts);
    b.append(tr);
  });
  t.append(b);
  return t;
}

/* A switch of a server, saved at once. */
function drvSwitch(s, key, text) {
  const l = el('label', 'ctl'), box = el('input');
  box.type = 'checkbox';
  box.checked = !!s[key];
  box.onchange = async () => {
    box.disabled = true;
    if ((await api('drivers/server', { id: s.id, [key]: box.checked })).ok) toast(uiText('Saved'));
    driversPage();
  };
  l.append(box, el('span', null, esc(text)));
  return l;
}

const DRV_NO_ID = () => uiText('Who joins by address, which ACECM\'s Play page does too, sends no Steam ID, so no ban stops them. With this on they are refused, and everyone has to join from the server list in the game.');
const DRV_ALLOW = () => uiText('Nobody else gets in, and the driver password is not asked. Spectators still get in, and so does anyone who joins with the admin password.');
const DRV_WEB = () => uiText('This server reads its entry list from a web address. EVO then ignores the lists of ACECM.');
const DRV_NO_ADMIN = () => uiText('Set an admin password too: without it you cannot join from the Play page yourself.');

function drvBans(d) {
  const card = el('div', 'card');
  const row = el('div', 'row wrap list-head');
  const add = el('button', 'sm', uiText('Ban by Steam ID'));
  add.onclick = () => drvBan(d, []);
  row.append(el('h2', 'grow', uiText('Banned')), add);
  card.append(row, el('div', 'tiny dim res-note', uiText('A ban goes by the Steam ID, so another name does not help. It counts from the next start of a server.')));
  card.append(d.bans.length ? drvTable(d, 'bans', d.bans, uiText('Unban')) : el('div', 'empty', uiText('Nobody is banned.')));
  if (d.servers.length) {
    const det = el('details');
    det.open = d.servers.some(s => s.refuse_no_id);
    det.append(el('summary', 'tiny dim', uiText('Drivers without a Steam ID')), el('div', 'tiny dim res-note', DRV_NO_ID()));
    d.servers.forEach(s => {
      const l = drvSwitch(s, 'refuse_no_id', s.name || s.id);
      if (s.no_id) l.lastChild.append(el('div', 'tiny warn-text', uiText('{0} joined like that since it started', s.no_id)));
      if (s.web) l.lastChild.append(el('div', 'tiny warn-text', DRV_WEB()));
      det.append(l);
    });
    card.append(det);
  }
  return card;
}

function drvAllow(d) {
  const card = el('div', 'card');
  const row = el('div', 'row wrap list-head');
  const add = el('button', 'sm', uiText('Add drivers'));
  add.onclick = () => drvAdd(d, 'allow', []);
  row.append(el('h2', 'grow', uiText('Allow list')), add);
  card.append(row, el('div', 'tiny dim res-note', uiText('For a closed league: switch it on for a server, and only the drivers on the list get in, from its next start.')), el('div', 'tiny dim res-note', DRV_ALLOW()));
  d.servers.forEach(s => {
    const l = drvSwitch(s, 'allow_only', s.name || s.id);
    const n = d.allow.filter(e => !e.server || e.server === s.id).length;
    if (s.allow_only && !n) l.lastChild.append(el('div', 'tiny warn-text', uiText('The list is empty, so nobody gets in.')));
    if (s.allow_only && !s.admin) l.lastChild.append(el('div', 'tiny warn-text', DRV_NO_ADMIN()));
    if (s.allow_only && s.web) l.lastChild.append(el('div', 'tiny warn-text', DRV_WEB()));
    card.append(l);
  });
  card.append(d.allow.length ? drvTable(d, 'allow', d.allow, uiText('Take off')) : el('div', 'empty', uiText('Nobody is on it.')));
  return card;
}

const drvArea = () => {
  const a = el('textarea');
  a.rows = 3;
  a.placeholder = '7656119…';
  return a;
};
const drvField = (label, inp) => { const l = el('label', 'f', '<span>' + esc(label) + '</span>'); l.append(inp); return l; };

/* Ban somebody: a note, and where. */
function drvBan(d, who) {
  const box = resBox(who.length ? uiText('Ban {0}?', drvName(who[0])) : uiText('Ban by Steam ID'));
  const text = drvArea(), note = el('input'), sel = drvPickServer(d, '', uiText('All your servers'));
  note.maxLength = 300;
  if (!who.length) box.body.append(drvField(uiText('Steam IDs, or links to Steam profiles with the ID in them'), text));
  box.body.append(drvField(uiText('Note (optional)'), note), drvField(uiText('Where'), sel));
  const go = el('button', 'primary', uiText('Ban')), no = el('button', null, uiText('Cancel'));
  no.onclick = box.close;
  go.onclick = async () => {
    go.disabled = true;
    const r = await api('drivers/add', { list: 'bans', server: sel.value, note: note.value, ids: who.map(w => ({ id: w.id, name: w.name })), text: text.value }, { quiet: true });
    go.disabled = false;
    if (!r.ok) { toast(drvFault(r.error), true); return; }
    box.close();
    const here = who.length ? drvOn(d, who[0].id).find(o => !sel.value || o.server.id === sel.value) : null;
    toast(uiText('Banned from the next start on'));
    await driversPage();
    if (here) drvNow(who[0], here);
  };
  box.foot.append(go, no);
  (who.length ? note : text).focus();
}
function drvFault(e) {
  return e === 'no Steam ID found' ? uiText('No Steam ID in there: it has 17 digits and starts with 7656119.') : e || uiText('bad response');
}

/* The host is in the game: what to type there. */
function drvNow(who, here) {
  const box = resBox(uiText('{0} is still on {1}', drvName(who), here.server.name));
  const line = t => {
    const r = el('div', 'row'), c = el('button', 'sm', uiText('Copy'));
    c.onclick = async () => { try { await navigator.clipboard.writeText(t); toast(uiText('Copied!')); } catch (e) {} };
    r.append(el('code', 'grow drv-code', esc(t)), c);
    return r;
  };
  const a = here.server.admin;
  if (!a) box.body.append(el('div', null, uiText('Only an admin can send someone off a running server, and this one has no admin password. Set one in its form: it counts from the next start.')));
  else {
    box.body.append(el('div', null, a === 'chat' ? uiText('Join the server, open the chat and type these two lines:')
      : uiText('Your admin password has capital letters or spaces, which the chat of EVO cannot read. Join the server with it as the server password, then type this in the chat:')));
    if (a === 'chat') box.body.append(el('code', 'drv-code', '/admin ' + esc(uiText('<your admin password>'))));
    box.body.append(line('/ban ' + here.number));
  }
  const ok = el('button', 'primary', uiText('Close'));
  ok.onclick = box.close;
  box.foot.append(ok);
}

/* More people for the allow list: known ones, or pasted numbers. */
async function drvAdd(d, list, who) {
  if (who.length && d.servers.length < 2) {
    const r = await api('drivers/add', { list, server: '', ids: who.map(w => ({ id: w.id, name: w.name })) });
    if (r.ok) toast(uiText('Saved'));
    return driversPage();
  }
  const box = resBox(who.length ? uiText('Put {0} on the allow list?', drvName(who[0])) : uiText('Add drivers'));
  const text = drvArea(), sel = drvPickServer(d, '', uiText('All your servers')), picked = new Set(who.map(w => w.id));
  const go = el('button', 'primary', uiText('Add')), no = el('button', null, uiText('Cancel'));
  if (!who.length) {
    const rest = d.seen.filter(s => !d.allow.some(e => e.id === s.id && !e.server) && !d.bans.some(e => e.id === s.id));
    if (rest.length) {
      const wrap = el('div', 'list');
      rest.forEach(s => {
        const l = el('label', 'chk'), c = el('input');
        c.type = 'checkbox';
        c.onchange = () => { if (c.checked) picked.add(s.id); else picked.delete(s.id); };
        l.append(c, el('span', 'grow', esc(drvName(s)) + ' <span class="tiny dim drv-id">' + esc(s.id) + '</span>'), el('span', 'tiny dim', esc(resDate(s.at))));
        wrap.append(l);
      });
      const all = el('button', 'sm', uiText('Choose all'));
      all.onclick = () => wrap.querySelectorAll('input').forEach(c => { if (!c.checked) c.click(); });
      const head = el('div', 'row');
      head.append(el('div', 'tiny dim grow', uiText('Known from your servers and their results')), all);
      box.body.append(head, wrap);
    }
    box.body.append(drvField(uiText('Steam IDs, or links to Steam profiles with the ID in them'), text));
  }
  box.body.append(drvField(uiText('Where'), sel));
  no.onclick = box.close;
  go.onclick = async () => {
    go.disabled = true;
    const ids = [...who, ...d.seen].filter(s => picked.has(s.id)).map(s => ({ id: s.id, name: s.name }));
    const r = await api('drivers/add', { list, server: sel.value, ids, text: text.value }, { quiet: true });
    go.disabled = false;
    if (!r.ok) { toast(drvFault(r.error), true); return; }
    box.close();
    toast(uiText('Saved'));
    driversPage();
  };
  box.foot.append(go, no);
}
