/* ACECM UI - cars. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* ----------------------------------------------------------------- cars -- */

/* The 3D viewer picker. These are the cars inside the CLIENT package, which is
   a different set from cars.json above: that lists what the dedicated server
   can load, this lists what actually has geometry to show. */

/* Livery chips for the 3D viewer: the car's visual presets (trims / skins),
   from `evoview --list-liveries` - cached on disk by the backend and here per
   session, so a second look is instant. Picking one switches the viewer that
   is already showing this car in place (evoview reads `livery <stem>` on its
   stdin, ~150 ms), or opens it wearing that livery. The game's UI name is the
   label; the preset stem and race number are the tooltip. */
const liveryCache = {};
function liveryPicker(carId, label) {
  const box = el('div', 'livery-picker');
  box.style.cssText = 'display:flex;flex-wrap:wrap;gap:4px 12px;margin-top:6px';
  const load = liveryCache[carId]
    || (liveryCache[carId] = api('viewer/liveries?id=' + encodeURIComponent(carId)));
  load.then(d => {
    const list = (d && d.liveries) || [];
    if (list.length < 2) {
      if (d && d.error) box.append(el('span', 'tiny dim', esc(d.error)));
      return;
    }
    box.append(el('span', 'tiny dim', uiText('Livery')));
    list.forEach((l, i) => {
      const c = el('a', 'chip', esc(l.name || l.stem));
      c.title = l.stem + (l.number ? '  ·  #' + l.number : '') + (i === 0 ? '  ·  ' + uiText('default') : '');
      c.onclick = async () => {
        box.querySelectorAll('.chip').forEach(x => x.classList.remove('on'));
        c.classList.add('on');
        const r = await api('viewer/open', { id: carId, livery: l.stem });
        toast(r && r.ok ? (label || carId) + ' · ' + (l.name || l.stem)
                        : ((r && r.error) || uiText('could not open the viewer')), !(r && r.ok));
      };
      box.append(c);
    });
  });
  return box;
}

let carFilter = '';

/* Installed car mods, and getting rid of one.

   ⚠ A car mod has TWO homes: the client's folder so you can drive it, and the
   dedicated server's so it can host it. A mod present on one side only loads
   for one of you, which surfaces as a join rejection rather than anything
   naming the mod - so both sides are shown per mod rather than a single tick. */
async function modStrip(p) {
  const [srv, cli] = [await api('mods?side=server'), await api('mods?side=client')];
  const names = [...new Set([...(srv.mods || []), ...(cli.mods || [])]
    .map(m => m.name))].sort();
  const c = el('div', 'card');
  c.innerHTML = `<h2>${uiText('Car mods · {0}', names.length)}</h2>`;
  const add = el('div', 'row wrap');
  const path = el('input');
  path.placeholder = uiText('Folder, .zip or .7z holding <mod>.kspkg + <mod>.json…');
  path.style.minWidth = '340px';
  const go = el('button', 'sm primary', uiText('Install'));
  go.onclick = async () => {
    if (!path.value.trim()) { toast(uiText('Give a path first'), true); return; }
    toast(uiText('Installing…'));
    const body = { path: path.value.trim() };
    let r = await apiLong('mods/install', body);
    // already installed: ask, then install over it (as a dropped file does)
    if (r && r.need_confirm) {
      if (!await overwritePrompt(r)) { toast(uiText('Install cancelled')); return; }
      r = await apiLong('mods/install', { ...body, overwrite: true });
    }
    const ok = r && r.ok !== false && !r.error;
    toast(ok ? uiText('Installed — check both sides below') : (r.error || uiText('Install failed')), !ok);
    carsPage();
  };
  add.append(path, go);
  c.append(add);

  if (!names.length) {
    c.append(el('div', 'empty', uiText('No car mods installed')));
  } else {
    const t = el('table');
    t.innerHTML = '<thead><tr><th>' + uiText('Mod') + '</th><th>' + uiText('Client') + '</th><th>' + uiText('Server') + '</th>'
      + '<th></th></tr></thead>';
    const tb = el('tbody');
    const has = (list, n) => (list || []).some(m => m.name === n);
    names.forEach(n => {
      const tr = el('tr');
      const onC = has(cli.mods, n), onS = has(srv.mods, n);
      tr.innerHTML = `<td>${esc(n)}</td>`
        + `<td><span class="pill ${onC ? 'on' : 'off'}"><i class="dot"></i>`
        + `${onC ? uiText('yes') : uiText('no')}</span></td>`
        + `<td><span class="pill ${onS ? 'on' : 'off'}"><i class="dot"></i>`
        + `${onS ? uiText('yes') : uiText('no')}</span></td>`;
      const td = el('td');
      const rm = el('button', 'sm danger', uiText('Remove'));
      rm.onclick = async () => {
        if (!await ask(uiText('Remove "{0}" from both sides?', n))) return;
        const r = await api('mods/remove', { name: n });
        toast(r && r.error ? r.error : uiText('Removed'), !!(r && r.error));
        carsPage();
      };
      td.append(rm);
      tr.append(td);
      tb.append(tr);
    });
    t.append(tb);
    c.append(t);
  }
  p.append(c);
}

/* ---- cars ---------------------------------------------------------------
   Master-detail, after Content Manager: one dense list of everything on the
   left, one car's details on the right.

   ⚠ This page used to stack FOUR views of the same 114 cars - a picture
   gallery, a searchable text list, a "models seen on this server" list and a
   note about mods - so you scrolled past the same cars three times before
   reaching anything new. One list, one detail pane, filters instead of
   sections.

   ⚠ Two different ids, and the difference is invisible if you get it wrong.
   The list and its renders are keyed by MODEL (ks_abarth_695_biposto); a
   server's allowed-cars list is keyed by PRESET (preset_695b_mech_1), and one
   model usually has several presets. Allowing "a car" therefore means allowing
   every preset of that model.                                               */
let carSel = null;          // selected model id
let carScope = 'all';       // all | kunos | mods
let carThumbBuild = false;  // only ever kick one build off per session

/* Fill in car pictures that were never rendered.

   Renders are keyed by MODEL, the same id thumbs/status reports, so the two
   lists can be compared directly - comparing against preset ids finds
   everything missing and would rebuild the world. Runs at most once per
   session, and only when something is actually absent. */
async function buildMissingCarThumbs(models) {
  if (carThumbBuild) return;
  const st = await api('thumbs/status');
  if (!st || st.error) return;
  const have = new Set((st.have || []).filter(h => !h.endsWith('@big')));
  const missing = models.filter(m => m.model && !have.has(m.model));
  if (!missing.length || st.state === 'running') return;
  carThumbBuild = true;
  toast(missing.length === 1 ? uiText('Rendering {0} missing car picture in the background…', missing.length)
    : uiText('Rendering {0} missing car pictures in the background…', missing.length));
  const r = await api('thumbs/build', {});
  if (!r || r.error) { carThumbBuild = false; return; }
  liveWatch(s => s.thumbs, j => j.state === 'running', j => {
    // repaint so the new pictures actually appear, but only if the user is
    // still looking at this page
    if (j.made) {
      toast(j.made === 1 ? uiText('{0} car picture rendered', j.made) : uiText('{0} car pictures rendered', j.made));
      if (_page === 'cars') carsPage();
    }
  });
}

async function carsPage() {
  const [cat, viewer, pr] = await Promise.all([
    api('cars'), api('viewer/cars'), api('profiles'),
  ]);
  const p = $('#page');
  p.innerHTML = '';

  const cars = cat.cars || [];
  const renderable = new Set(((viewer && viewer.cars) || []).map(c => c.id || c));
  const profs = (pr && pr.profiles) || [];

  // one entry per MODEL, carrying its presets
  const models = new Map();
  cars.forEach(c => {
    const key = c.model || c.id;
    if (!models.has(key)) {
      models.set(key, { model: key, label: c.label, brand: c.brand || '',
                        kunos: !!c.kunos, mod: !!c.mod, presets: [] });
    }
    const m = models.get(key);
    m.presets.push(c);
    if (c.mod) m.mod = true;
    if (!c.kunos) m.kunos = false;
  });
  const all = [...models.values()].sort((a, b) =>
    (a.brand || '').localeCompare(b.brand || '') || a.label.localeCompare(b.label));

  // ⚠ The list's own image request is make=False on purpose - rendering
  // inline used to launch evoview per row and steal focus while typing. So a
  // car with no cached render just shows nothing, for ever, and there was no
  // sign that a render was all it needed. Build the missing ones once, in the
  // background: render_car returns immediately for anything already cached,
  // so this costs only the cars that are actually missing.
  buildMissingCarThumbs(all);

  const wrap = el('div', 'split');
  const leftCol = el('div', 'split-list');
  const rightCol = el('div', 'split-detail');
  wrap.append(leftCol, rightCol);
  p.append(wrap);

  // ---- filters ----------------------------------------------------------
  const bar = el('div', 'filterbar');
  const search = el('input');
  search.placeholder = uiText('Filter cars…');
  search.value = carFilter;
  search.oninput = () => { carFilter = search.value.toLowerCase(); drawList(); };
  const chips = el('div', 'chips');
  [['all', uiText('All')], ['kunos', uiText('Kunos')], ['mods', uiText('Mods')]].forEach(([k, lbl]) => {
    const a = el('a', 'chip' + (carScope === k ? ' on' : ''), lbl);
    a.dataset.scope = k;
    a.onclick = () => { carScope = k; drawList(); };
    chips.append(a);
  });
  bar.append(search, chips);
  leftCol.append(bar);

  const list = el('div', 'rows');
  leftCol.append(list);
  const count = el('div', 'tiny dim');
  leftCol.append(count);

  function match(m) {
    if (carScope === 'kunos' && !m.kunos) return false;
    if (carScope === 'mods' && !m.mod) return false;
    if (!carFilter) return true;
    return (m.label + ' ' + m.model + ' ' + m.brand).toLowerCase()
      .includes(carFilter);
  }

  function drawList() {
    list.innerHTML = '';
    const rows = all.filter(match);
    count.textContent = uiText('{0} of {1} cars · {2} Kunos · {3} modded', rows.length, all.length, cat.kunos, cat.mods);
    if (!rows.length) { list.append(el('div', 'empty', uiText('No matches'))); return; }
    let brand = null;
    rows.forEach(m => {
      if (m.brand !== brand) {
        brand = m.brand;
        list.append(el('div', 'rowhead', esc(brand || uiText('Other'))));
      }
      const r = el('a', 'rowitem' + (carSel === m.model ? ' on' : ''));
      r.innerHTML = '<span class="name">' + esc(m.label) + '</span>'
        + (m.mod ? '<span class="tag">' + uiText('mod') + '</span>' : '')
        + (m.presets.length > 1
            ? '<span class="tag dim">' + m.presets.length + '</span>' : '');
      r.onclick = () => { carSel = m.model; drawList(); drawDetail(); };
      list.append(r);
    });
    // keep the chip row honest after a scope change
    [...chips.children].forEach(c =>
      c.classList.toggle('on', c.dataset.scope === carScope));
  }

  // ---- detail -----------------------------------------------------------
  function drawDetail() {
    rightCol.innerHTML = '';
    const m = models.get(carSel);
    if (!m) {
      // an empty half-page reads as broken; show the first car instead
      const first = all.filter(match)[0];
      if (first && models.get(first.model)) {
        carSel = first.model;
        drawList();
        drawDetail();
        return;
      }
      rightCol.append(el('div', 'empty', uiText('Pick a car on the left')));
      return;
    }
    const head = el('div', 'dhead');
    head.innerHTML = '<div class="dbrand">' + esc(m.brand || '') + '</div>'
      + '<h2 class="dname">' + esc(m.label) + '</h2>'
      + '<div class="tiny dim">' + esc(m.model) + '</div>';
    rightCol.append(head);

    const shot = el('div', 'dshot');
    const img = el('img');
    img.loading = 'lazy';
    img.alt = m.label;
    // ⚠ big=1: the list thumbnail is 480px and this pane is far wider, so
    // reusing it here shows an upscaled, soft picture. This renders the one
    // car being looked at at full size, and the request may take a moment
    // the first time because evoview has to draw it.
    const shotUrl = (force) => 'api/thumb/car?big=1&id='
      + encodeURIComponent(m.model) + (force ? '&force=1&t=' + Date.now() : picV());
    img.src = shotUrl(false);
    // ⚠ A car with no render must not leave a broken-image icon sitting in
    // the middle of the pane - say what is missing instead.
    img.onerror = () => {
      shot.innerHTML = '';
      shot.append(el('div', 'empty', renderable.has(m.model)
        ? uiText('Render not built yet') : uiText('No 3D model available for this car')));
    };
    shot.append(img);
    rightCol.append(shot);

    const acts = el('div', 'row wrap');
    const view = el('button', 'sm primary', uiText('View in 3D'));
    view.disabled = !renderable.has(m.model);
    if (view.disabled) view.title = uiText('The viewer has no folder for this car');
    view.onclick = async () => {
      view.disabled = true;
      const r = await api('viewer/open', { id: m.model });
      view.disabled = false;
      toast(r && r.ok ? uiText('Opening {0} in the viewer', m.label)
                      : ((r && r.error) || uiText('could not open the viewer')),
            !(r && r.ok));
    };
    const shoot = el('button', 'sm', uiText('Re-render photo'));
    shoot.title = uiText('Draw this car again with evoview, replacing the cached image');
    shoot.onclick = async () => {
      shoot.disabled = true;
      const was = shoot.textContent;
      shoot.textContent = uiText('rendering…');
      // the browser will not re-fetch an identical URL, hence the timestamp
      await new Promise(done => {
        const probe = new Image();
        probe.onload = probe.onerror = done;
        probe.src = shotUrl(true);
      });
      img.src = shotUrl(true);
      shoot.disabled = false;
      shoot.textContent = was;
      toast(uiText('Re-rendered {0}', m.label));
    };
    acts.append(view, shoot);
    rightCol.append(acts);
    if (renderable.has(m.model)) rightCol.append(liveryPicker(m.model, m.label));

    // ---- allowed on a server -------------------------------------------
    const pol = el('div', 'card');
    pol.innerHTML = '<h2>' + uiText('Allowed on a server') + '</h2>';
    const psel = el('select');
    const none = el('option', null, uiText('Pick a server profile…'));
    none.value = '';
    psel.append(none);
    profs.forEach(x => {
      const o = el('option', null, x.name);
      o.value = x.id;
      if (x.id === galProfile) o.selected = true;
      psel.append(o);
    });
    psel.onchange = () => { galProfile = psel.value; drawDetail(); };
    pol.append(psel);

    const prof = profs.find(x => x.id === galProfile) || null;
    if (prof) {
      const allowed = new Set(prof.cars || []);
      const ids = m.presets.map(x => x.id);
      const on = ids.every(id => allowed.has(id));
      const state = el('div', 'tiny dim');
      state.style.margin = '8px 0';
      const extra = (prof.cars || []).length;
      state.textContent = prof.allow_kunos
        ? (extra ? uiText('All Kunos cars are allowed, plus {0} extra', extra)
                 : uiText('All Kunos cars are allowed'))
        : (extra ? uiText('{0} car(s) allowed explicitly', extra)
                 : uiText('No cars allowed explicitly yet'));
      pol.append(state);
      const t = el('button', 'sm ' + (on ? 'danger' : 'primary'),
                   on ? uiText('Remove from this server') : uiText('Allow on this server'));
      t.onclick = async () => {
        const set = new Set(prof.cars || []);
        // every preset of the model moves together - a half-allowed car looks
        // identical to an allowed one in the game's list
        ids.forEach(id => on ? set.delete(id) : set.add(id));
        prof.cars = [...set];
        const r = await api('profiles/save', prof);
        if (r && r.error) { toast(r.error, true); return; }
        toast(on ? uiText('Removed {0}', m.label) : uiText('Allowed {0}', m.label));
        drawDetail();
      };
      pol.append(t);
    }
    rightCol.append(pol);

    if (m.presets.length) {
      const pc = el('div', 'card');
      pc.innerHTML = '<h2>' + uiText('Presets · {0}', m.presets.length) + '</h2>';
      const rows = el('div', 'rows');
      m.presets.forEach(x => {
        const r = el('div', 'rowitem');
        r.innerHTML = '<span class="name">' + esc(x.label) + '</span>'
          + '<span class="id">' + esc(x.id) + '</span>';
        rows.append(r);
      });
      pc.append(rows);
      rightCol.append(pc);
    }
  }

  drawList();
  drawDetail();

  // Installing and removing car mods is a real job that belongs on this page,
  // so it stays - below the browser rather than competing with it.
  await modStrip(p);
}
