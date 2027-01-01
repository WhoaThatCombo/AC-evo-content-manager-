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
  const real = el('button', null, uiText('Map of a real place'));
  real.title = uiText('Pick a town, a mountain pass or your own street on a world map');
  real.hidden = !d.places;
  real.onclick = () => mapsPlace(d);
  row.append(txt, real, add);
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
      drive.title = m.roam
        ? uiText('Free roam with traffic, with the car you drove last')
        : uiText('A practice session on it, with the car you drove last');
      drive.disabled = running;
      drive.onclick = async () => {
        const x = await api('maps/drive', { id: m.id });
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

/* A map of a real place: a world map to pick a square on. ACECM fetches the
   streets, houses, woods and heights of it and the editor makes a map of them
   (realplace.rs). The pictures come from OpenStreetMap through ACECM, which
   keeps them. */
const PLACE = { lat: 50.3830, lon: 6.9300, z: 13, half: 1500 };

function placeMap(box, onMove) {
  const TILE = 256, CAP = 17;
  const M = el('div', 'pm-map');
  const layer = el('div', 'pm-tiles'), square = el('div', 'pm-square');
  const by = el('div', 'pm-by', '© OpenStreetMap contributors');
  const plus = el('button', 'sm', '+'), minus = el('button', 'sm', '−');
  plus.setAttribute('aria-label', uiText('Closer'));
  minus.setAttribute('aria-label', uiText('Further away'));
  const zoomBox = el('div', 'pm-zoom');
  zoomBox.append(plus, minus);
  M.append(layer, square, zoomBox, by);
  box.append(M);
  // the world is 1 wide: x to the east, y to the south
  const toX = lon => lon / 360 + .5;
  const toY = lat => .5 - Math.log(Math.tan(Math.PI / 4 + lat * Math.PI / 360)) / (2 * Math.PI);
  let x = toX(PLACE.lon), y = toY(PLACE.lat);
  const lat = () => (2 * Math.atan(Math.exp((.5 - y) * 2 * Math.PI)) - Math.PI / 2) * 180 / Math.PI;
  const pics = new Map();
  function draw() {
    const w = M.clientWidth, h = M.clientHeight, n = 2 ** PLACE.z, px = TILE * n;
    y = Math.min(Math.max(y, .02), .98);
    x -= Math.floor(x);
    const left = x * px - w / 2, top = y * px - h / 2;
    const want = new Set();
    for (let i = Math.floor(left / TILE); i * TILE < left + w; i++) {
      for (let j = Math.max(0, Math.floor(top / TILE)); j < n && j * TILE < top + h; j++) {
        const k = PLACE.z + '/' + i + '/' + j;
        want.add(k);
        let p = pics.get(k);
        if (!p) {
          p = new Image(TILE, TILE);
          p.alt = '';
          p.draggable = false;
          p.src = '/api/maps/place/tile?z=' + PLACE.z + '&x=' + ((i % n) + n) % n + '&y=' + j;
          p.onerror = () => { p.style.visibility = 'hidden'; };
          pics.set(k, p);
          layer.append(p);
        }
        p.style.transform = 'translate(' + Math.round(i * TILE - left) + 'px,' + Math.round(j * TILE - top) + 'px)';
      }
    }
    for (const [k, p] of pics) if (!want.has(k)) { p.remove(); pics.delete(k); }
    PLACE.lat = lat();
    PLACE.lon = (x - .5) * 360;
    const side = PLACE.half * 2 / (40075016.686 * Math.cos(PLACE.lat * Math.PI / 180)) * px;
    square.style.width = square.style.height = side + 'px';
    square.style.display = side < 6 ? 'none' : '';
    onMove();
  }
  function zoom(d, ex, ey) {
    const z = Math.min(Math.max(PLACE.z + d, 2), CAP);
    if (z === PLACE.z) return;
    // what is under the pointer stays there
    const was = TILE * 2 ** PLACE.z, px = TILE * 2 ** z;
    const ox = ex === undefined ? 0 : ex - M.clientWidth / 2, oy = ey === undefined ? 0 : ey - M.clientHeight / 2;
    x += ox / was - ox / px;
    y += oy / was - oy / px;
    PLACE.z = z;
    draw();
  }
  let from = null, turned = 0;
  M.onpointerdown = e => { if (e.button || e.target.closest('button')) return; from = [e.clientX, e.clientY]; M.setPointerCapture(e.pointerId); };
  M.onpointermove = e => {
    if (!from) return;
    const px = TILE * 2 ** PLACE.z;
    x -= (e.clientX - from[0]) / px;
    y -= (e.clientY - from[1]) / px;
    from = [e.clientX, e.clientY];
    draw();
  };
  M.onpointerup = M.onpointercancel = () => { from = null; };
  M.ondblclick = e => { if (e.target.closest('button')) return; const r = M.getBoundingClientRect(); zoom(1, e.clientX - r.left, e.clientY - r.top); };
  M.addEventListener('wheel', e => {
    e.preventDefault();
    // (a touchpad sends many small steps)
    turned += e.deltaY * (e.deltaMode ? 33 : 1);
    if (Math.abs(turned) < 60) return;
    const r = M.getBoundingClientRect();
    zoom(turned < 0 ? 1 : -1, e.clientX - r.left, e.clientY - r.top);
    turned = 0;
  }, { passive: false });
  plus.onclick = () => zoom(1);
  minus.onclick = () => zoom(-1);
  // as close as the whole square allows
  const fit = () => {
    const room = Math.min(M.clientWidth, M.clientHeight) * .8;
    const world = PLACE.half * 2 / (40075016.686 * Math.cos(PLACE.lat * Math.PI / 180));
    PLACE.z = Math.min(Math.max(Math.floor(Math.log2(room / world / TILE)), 2), CAP);
    draw();
  };
  return { draw, fit, go(a, o) { x = toX(o); y = toY(a); PLACE.lat = a; fit(); } };
}

function placeCss() {
  if (document.getElementById('pm-css')) return;
  const s = document.createElement('style');
  s.id = 'pm-css';
  s.textContent = `
  .pk-box.pm-box{width:min(920px,94vw);max-width:none}
  .pm-map{position:relative;height:min(46vh,430px);overflow:hidden;border-radius:8px;border:1px solid var(--line);background:#aad3df;cursor:grab;touch-action:none;user-select:none}
  .pm-map:active{cursor:grabbing}
  .pm-tiles img{position:absolute;left:0;top:0;max-width:none;pointer-events:none}
  .pm-square{position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);border:2px solid var(--accent);box-shadow:0 0 0 2000px #0005;pointer-events:none;box-sizing:border-box}
  .pm-zoom{position:absolute;right:10px;top:10px;display:flex;flex-direction:column;gap:4px}
  .pm-zoom button{width:30px;height:30px;padding:0;font-size:17px;background:#1b2028;color:#fff}
  .pm-by{position:absolute;right:0;bottom:0;padding:2px 6px;font-size:10.5px;background:#fffc;color:#222}
  .pm-found{display:flex;flex-direction:column;gap:2px;margin:6px 0 0}
  .pm-found button{text-align:left;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .pm-row{display:flex;flex-wrap:wrap;gap:10px 18px;align-items:center;margin-top:12px}
  .pm-row label{display:inline-flex;align-items:center;gap:6px}
  .pm-row input[type=checkbox]{width:auto;margin:0;accent-color:var(--accent)}
  .pm-row select{width:auto}
  `;
  document.head.append(s);
}

const placeStep = s => ({ place: uiText('Looking the place up'), roads: uiText('Getting roads, houses and woods'), heights: uiText('Getting the hills'),
  map: uiText('Laying the roads on the land') }[s] || uiText('Starting'));

function mapsPlace(d) {
  placeCss();
  const veil = el('div', 'pk-veil');
  const box = el('div', 'pk-box ask-box pm-box');
  const head = el('div', 'pk-head');
  const shut = el('button', 'pk-x', '×');
  head.append(el('h3', null, uiText('A map of a real place')), shut);
  const body = el('div', 'pk-body pk-pad');
  body.append(el('div', 'tiny dim', uiText('Move the map until the place you want is in the square. Its roads, houses, woods and hills become a map you can drive and change.')));
  // ---- search
  const sr = el('div', 'row');
  sr.style.margin = '10px 0';
  const q = el('input');
  q.placeholder = uiText('Town, pass, circuit… and Enter');
  q.style.flex = '1';
  const find = el('button', 'sm', uiText('Search'));
  sr.append(q, find);
  const found = el('div', 'pm-found');
  body.append(sr, found);
  const where = el('span', 'tiny dim');
  const map = placeMap(body, () => { where.textContent = PLACE.lat.toFixed(4) + ', ' + PLACE.lon.toFixed(4); });
  // what was searched for names the map while it is still in the square
  let picked = null;
  const nameIt = () => {
    if (name.value.trim() || !picked) return name.value;
    const up = Math.abs(picked.lat - PLACE.lat) * 111320, over = Math.abs(picked.lon - PLACE.lon) * 111320 * Math.cos(PLACE.lat * Math.PI / 180);
    return Math.max(up, over) < PLACE.half && !/^[-\d.]+$/.test(picked.name.split(',')[0]) ? picked.name.split(',')[0] : '';
  };
  const look = async () => {
    if (!q.value.trim()) return;
    find.disabled = true;
    const r = await apiLong('maps/place/search?q=' + encodeURIComponent(q.value.trim()));
    find.disabled = false;
    found.innerHTML = '';
    if (!r.ok) { toast(r.error || uiText('could not search'), true); return; }
    if (!r.places.length) { found.append(el('div', 'tiny dim', uiText('Nothing found.'))); return; }
    const go = p => { picked = p; map.go(p.lat, p.lon); };
    go(r.places[0]);
    if (r.places.length > 1) {
      for (const p of r.places.slice(0, 4)) {
        const b = el('button', 'sm', esc(p.name));
        b.title = p.name;
        b.onclick = () => go(p);
        found.append(b);
      }
      found.style.marginBottom = '10px';
    }
  };
  find.onclick = look;
  q.onkeydown = e => { if (e.key === 'Enter') look(); };
  // ---- how much of it
  const row = el('div', 'pm-row');
  const size = el('select');
  for (const h of [1000, 1500, 2000, 3000]) {
    const o = el('option', null, uiText('{0} × {0} km', h / 500));
    o.value = h;
    size.append(o);
  }
  size.value = PLACE.half;
  size.onchange = () => { PLACE.half = +size.value; map.fit(); };
  const roads = el('select');
  [uiText('Main roads'), uiText('All roads'), uiText('Also yards and field tracks')].forEach((t, k) => { const o = el('option', null, t); o.value = k; roads.append(o); });
  roads.value = 1;
  const tick = t => { const l = el('label', 'tiny', '<input type="checkbox" checked> ' + t); return [l, l.querySelector('input')]; };
  const [hl, houses] = tick(uiText('Houses')), [wl, woods] = tick(uiText('Woods'));
  const lab = (t, n) => { const l = el('label', 'tiny', '<span>' + t + '</span>'); l.append(n); return l; };
  row.append(lab(uiText('Size'), size), lab(uiText('Roads'), roads), hl, wl, where);
  const row2 = el('div', 'pm-row');
  const name = el('input');
  name.maxLength = 34;
  name.placeholder = uiText('Name (empty: the name of the place)');
  name.style.flex = '1';
  const goB = el('button', 'primary', uiText('Make the map'));
  row2.append(name, goB);
  const say = el('div', 'tiny dim');
  say.style.marginTop = '10px';
  say.textContent = uiText('The place is asked from OpenStreetMap and public height maps. It usually takes a few seconds.');
  body.append(row, row2, say);
  box.append(head, body);
  veil.append(box);
  document.body.append(veil);
  let busy = false;
  const close = () => { if (busy) api('maps/place/stop', {}); veil.remove(); };
  shut.onclick = close;
  veil.onpointerdown = e => { if (e.target === veil && !busy) close(); };
  const wait = async () => {
    while (veil.isConnected) {
      const s = await api('maps/place');
      if (s.state === 'done') return s;
      if (s.state === 'error' || s.state === 'idle') return s;
      say.textContent = placeStep(s.step) + '…';
      await new Promise(r => setTimeout(r, 400));
    }
    return null;
  };
  goB.onclick = async () => {
    const r = await api('maps/place/new', { lat: PLACE.lat, lon: PLACE.lon, half: PLACE.half, name: nameIt(), roads: +roads.value, houses: houses.checked, woods: woods.checked });
    if (!r.ok) { toast(r.error || uiText('could not make the map'), true); return; }
    busy = goB.disabled = true;
    const s = await wait();
    busy = goB.disabled = false;
    if (!s) return;
    if (s.state !== 'done') {
      say.textContent = s.error || uiText('could not make the map');
      if (s.error !== 'stopped') toast(say.textContent, true);
      return;
    }
    veil.remove();
    await mapsPage();
    toast(uiText('The map is there. The editor opens it.'));
    if (d.editor) mapsOpen({ folder: s.folder }, false);
  };
  map.fit();
  q.focus();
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
