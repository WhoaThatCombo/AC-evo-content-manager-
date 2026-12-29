/* ACECM UI - maps. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* ------------------------------------------------------- track editor ---- */
// a build started here, and what the button that started it was for
let mapsTimer = null;

function mapsAgo(secs) {
  const d = Date.now() / 1000 - secs;
  if (d < 90) return uiText('just now');
  if (d < 5400) return uiText('{0} minutes ago', Math.round(d / 60));
  if (d < 129600) return uiText('{0} hours ago', Math.round(d / 3600));
  return uiText('{0} days ago', Math.round(d / 86400));
}

async function mapsPage() {
  const p = $('#page');
  if (mapsTimer) { clearInterval(mapsTimer); mapsTimer = null; }
  const [d, job] = await Promise.all([api('maps'), api('convert/status')]);
  p.innerHTML = '';
  if (!d || !d.ok) {
    p.append(el('div', 'err', esc((d && d.error) || uiText('could not load your maps'))));
    return;
  }
  const maps = d.maps || [];
  const head = el('div', 'card');
  const row = el('div', 'row list-head');
  const txt = el('div', 'grow');
  txt.append(el('h2', null, uiText('Your maps')), el('div', 'tiny dim',
    uiText('Draw a new map, or change one you have: roads, pits, cameras, scenery, people. Build puts it in the game. Somebody sent you a map (.acemap)? Drop it on this window.')));
  const add = el('button', 'primary', uiText('New map'));
  add.onclick = () => mapsNew(d);
  row.append(txt, add);
  head.append(row);
  if (!d.editor) {
    head.append(el('div', 'tiny dim', uiText('The editor comes with the next evoview; until then maps can be made but not opened.')));
  }
  p.append(head);

  if (!maps.length) {
    p.append(el('div', 'card').appendChild(el('div', 'empty',
      uiText('No maps yet. New map starts one: from empty land, a template, one of the game\'s tracks, or a map you have installed.'))).parentElement);
  }
  const running = job && job.state === 'running';
  for (const m of maps) {
    const c = el('div', 'card');
    const r = el('div', 'row');
    if (m.preview) {
      const img = el('img', 'map-pic');
      img.alt = '';
      img.loading = 'lazy';
      img.src = 'api/maps/preview?folder=' + encodeURIComponent(m.folder) + '&t=' + m.edited;
      img.onerror = () => img.remove();
      r.append(img);
    }
    const t = el('div', 'grow');
    t.append(el('b', null, esc(m.name || m.folder)));
    const facts = [m.base ? uiText('changes {0}', m.base) : (m.roads === 1 ? uiText('{0} road', m.roads) : uiText('{0} roads', m.roads)),
                   m.objects === 1 ? uiText('{0} thing placed', m.objects) : uiText('{0} things placed', m.objects),
                   uiText('changed {0}', mapsAgo(m.edited))];
    t.append(el('div', 'tiny dim meta', facts.map(x => `<span>${esc(x)}</span>`).join('')));
    r.append(t, el('span', 'pill ' + (m.installed && !m.stale ? 'on' : 'off'),
      '<i class="dot"></i>' + (m.installed ? (m.stale ? uiText('older version in the game') : uiText('in the game')) : uiText('not built'))));
    c.append(r);
    const acts = el('div', 'row wrap');
    acts.style.marginTop = '10px';
    const edit = el('button', 'primary sm', uiText('Edit'));
    edit.disabled = !d.editor;
    edit.onclick = () => mapsOpen(m, false);
    const build = el('button', 'sm', m.installed ? uiText('Build again') : uiText('Build'));
    build.title = uiText('Make the map and put it in the game');
    build.disabled = !d.builder || running;
    build.onclick = async () => {
      build.disabled = true;
      const x = await api('maps/build', { folder: m.folder, install: true });
      if (!x.ok) { toast(x.error || uiText('could not build'), true); build.disabled = false; return; }
      if (d.game) toast(uiText('The new version goes into the open game. If you are on this map, it goes back to the garage first.'));
      mapsPage();
    };
    acts.append(edit, build);
    if (m.installed) {
      const drive = el('button', 'sm', uiText('Drive'));
      drive.title = uiText('A practice session on it, with the car you drove last');
      drive.disabled = running;
      drive.onclick = async () => {
        const x = await api('drive', { via: 'sp', custom_track: m.name, game_mode: 'PRACTICE' });
        if (!x.ok) { toast(x.error || uiText('could not start'), true); return; }
        go('drive');
      };
      acts.append(drive);
      const host = el('button', 'sm', uiText('Host as free roam'));
      host.onclick = () => {
        _newServer = { game_mode: 'FREEROAM', name: m.name + ' free roam', fr_map: m.name };
        go('servers');
      };
      acts.append(host);
    }
    const rm = el('button', 'sm', uiText('Remove'));
    rm.onclick = async () => {
      if (!await ask(m.installed
        ? uiText('Remove the project "{0}"?\n\nIt is moved to the folder _removed beside your maps, and the built map stays in the game (Convert, or Content, takes it out).', m.name)
        : uiText('Remove the project "{0}"?\n\nIt is moved to the folder _removed beside your maps.', m.name), uiText('Remove'))) return;
      const x = await api('maps/remove', { folder: m.folder });
      toast(x.ok ? uiText('Moved to {0}', x.kept) : (x.error || uiText('could not remove')), !x.ok);
      mapsPage();
    };
    acts.append(el('div', 'grow'), rm);
    c.append(acts);
    if (job && String(job.car || '') === 'map:' + m.id && job.state !== 'idle') c.append(mapsJob(job));
    p.append(c);
  }
  p.append(el('div', 'tiny dim', uiText('Your maps are in {0}', esc(d.root))));

  if (running) {
    mapsTimer = setInterval(async () => {
      if (_page !== 'maps') { clearInterval(mapsTimer); mapsTimer = null; return; }
      const s = await api('convert/status');
      if (!s || s.state === 'running') {
        const box = document.querySelector('.map-job');
        if (box && s) box.replaceWith(mapsJob(s));
        return;
      }
      clearInterval(mapsTimer);
      mapsTimer = null;
      const res = s.result || {};
      toast(res.ok ? uiText('The map is in the game') : (res.error || uiText('the map could not be built')), !res.ok);
      mapsPage();
    }, 1200);
  }
}

function mapsJob(j) {
  const box = el('div', 'map-job tiny');
  const last = (j.lines || []).filter(l => !/^ACECM:/.test(l)).slice(-1)[0] || '';
  const res = j.result || {};
  if (j.state === 'running') {
    box.append(el('span', null, uiText('Building, {0} s. {1}', Math.round(j.secs), esc(last.replace(/^! /, '')))));
    const stop = el('button', 'sm', uiText('Stop'));
    stop.onclick = async () => { stop.disabled = true; await api('convert/cancel', {}); };
    box.append(stop);
  } else if (!res.ok) {
    box.classList.add('bad');
    box.append(el('span', null, esc(res.error || j.state)));
    if ((j.lines || []).length) {
      const det = el('details');
      det.append(el('summary', null, uiText('Details')), el('pre', null, esc(j.lines.slice(-80).join('\n'))));
      box.append(det);
    }
  }
  return box;
}

async function mapsOpen(m, replace) {
  const r = await api('maps/open', { folder: m.folder, replace });
  if (r && r.busy) {
    if (await ask(uiText('evoview is already running.\n\nStop it and open the editor instead?'), uiText('Open the editor'))) mapsOpen(m, true);
    return;
  }
  toast(r && r.ok ? uiText('The editor is starting') : ((r && r.error) || uiText('the editor could not start')), !(r && r.ok));
}

function mapsNew(d) {
  const veil = el('div', 'pk-veil');
  const box = el('div', 'pk-box ask-box');
  const head = el('div', 'pk-head');
  const x = el('button', 'pk-x', '×');
  head.append(el('h3', null, uiText('New map')), x);
  const body = el('div', 'pk-body pk-pad');
  const f = (label, node) => {
    const l = el('label', 'f', `<span>${label}</span>`);
    l.append(node);
    body.append(l);
  };
  const name = el('input');
  name.maxLength = 40;
  name.placeholder = uiText('My map');
  f(uiText('Name'), name);
  const from = el('select');
  const grp = (label, items) => {
    const g = el('optgroup');
    g.label = label;
    items.forEach(([v, lab]) => {
      const o = el('option', null, esc(lab));
      o.value = v;
      g.append(o);
    });
    from.append(g);
  };
  grp(uiText('Start from'), (d.templates || []).map(([k, lab]) => ['t:' + k, lab]));
  if ((d.stock || []).length) grp(uiText("Change one of the game's tracks"), d.stock.map(b => ['g:' + b.folder + '/' + b.layout, b.name]));
  if ((d.bases || []).length) grp(uiText('Change a map you have'), d.bases.map(b => ['b:' + b.folder, b.name]));
  f(uiText('Start with'), from);
  const note = el('div', 'tiny dim');
  const say = () => {
    note.textContent = { b: uiText('Your changes make a new map. The one you start from stays as it is.'),
      g: uiText("Your changes make a new track with this name. The game's own track is not touched.") }[from.value[0]] || '';
  };
  from.onchange = say;
  const goB = el('button', 'primary', uiText('Create'));
  goB.style.marginTop = '12px';
  const close = () => veil.remove();
  goB.onclick = async () => {
    const v = from.value;
    goB.disabled = true;
    const [folder, layout] = v.slice(2).split('/');
    const r = await api('maps/new', { name: name.value, ...(v[0] === 't' ? { template: folder } : { base: folder, layout }) });
    goB.disabled = false;
    if (!r.ok) { toast(r.error || uiText('could not make the map'), true); return; }
    close();
    await mapsPage();
    if (d.editor) mapsOpen(r, false);
  };
  name.onkeydown = e => { if (e.key === 'Enter') goB.click(); };
  body.append(note, goB);
  box.append(head, body);
  veil.append(box);
  document.body.append(veil);
  x.onclick = close;
  veil.onclick = e => { if (e.target === veil) close(); };
  name.focus();
}
