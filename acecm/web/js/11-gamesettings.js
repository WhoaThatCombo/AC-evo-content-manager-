/* ACECM UI - gamesettings. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* --------------------------------------------------------- game settings -- */
let gsFile = 'video.videosettings';
/* Other words people look for them by. */
const GS_ALSO = {
  ffb_gain: 'wheel strength', min_force: 'force feedback wheel', damper_gain: 'wheel resistance', device_settings: 'wheel rotation degrees',
  output_width: 'size', v_sync: 'vsync tearing', window_mode: 'display', fovs: 'camera angle', upscaling: 'dlss fsr', volumes: 'audio', tyres: 'tires',
};
/* Without accents and capitals, for the search. */
const gsNorm = x => String(x == null ? '' : x).normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().trim();
const gsNum = (n, digits) => Number(n).toLocaleString(document.documentElement.lang, { maximumFractionDigits: digits || 0, minimumFractionDigits: digits || 0 });
/* "cloudsCustomSettings", "wind_speed", "HEAVY_RAIN" -> words. */
const gsPlain = k => {
  const w = String(k).replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/_/g, ' ').trim().split(/\s+/)
    .map(x => (/^(vr|fov|lod|fps|ffb|dlss|fsr|msaa|abs|ui|ai|id|ers|drs)$/i.test(x) ? x.toUpperCase() : x.toLowerCase())).join(' ');
  return w.charAt(0).toUpperCase() + w.slice(1);
};
const gsName = k => (GS_NAMES[k] ? uiText(GS_NAMES[k]) : gsPlain(k));
let gsQuery = '';
let gsSection = 'picture';
let gsCar = '';
/* What was changed and not saved: file -> {path: value}. It outlives a rebuild
   of the page; only Save and Discard clear it. */
const gsEdits = {};
let gsAidEdits = {};
const gsHas = (o, k) => o !== null && typeof o === 'object' && k in o;
const gsGet = (o, path) => path.split('.').reduce((x, k) => (gsHas(x, k) ? x[k] : undefined), o);
const gsPut = (o, path, v) => {
  const ks = path.split('.'), last = ks.pop();
  const at = ks.reduce((x, k) => (gsHas(x, k) ? x[k] : undefined), o);
  if (at === null || typeof at !== 'object') return false;
  at[last] = v;
  return true;
};
// (the game spells one of its Off with a zero)
const gsWord = w => (w === '0ff' ? uiText('Off') : GS_WORDS[w] ? uiText(GS_WORDS[w]) : /^\d+$/.test(w) ? w + ' %' : /^\d+x$/.test(w) ? w : gsPlain(w));
// (the image style is saved as one word)
const gsPreset = v => (/^[A-Za-z_ ]+$/.test(v) ? gsWord(v.replace(/^videoOption/, '')) : String(v ?? ''));
const gsRound = n => Math.round(n * 1e4) / 1e4;

/* Windows key code -> what is printed on the key. */
function gsKey(c) {
  if (GS_KEYS[c]) return uiText(GS_KEYS[c]);
  if ((c >= 48 && c <= 57) || (c >= 65 && c <= 90)) return String.fromCharCode(c);
  if (c >= 96 && c <= 105) return uiText('Numpad {0}', c - 96);
  if (c >= 112 && c <= 135) return 'F' + (c - 111);
  // (the signs move with the keyboard layout, so the number is all there is)
  return uiText('Key {0}', c);
}
/* An action of the game in words, or null for one of its own tools. */
function gsAction(a, all) {
  if (typeof (a && a.input) !== 'string') return all && a ? uiText('Function {0}', a.input) : null;
  const raw = a.input.replace(/^Input(Action|Axis)_/, '');
  if (!all && /^(Editor|Dev|AIDev|CarDev|Terrain|Weather|Showroom|Reload)_/.test(raw)) return null;
  const [, id, multi] = raw.match(/^(.*?)(_X_\d+)?$/);
  const name = GS_ACTIONS[id] ? uiText(GS_ACTIONS[id]) : gsPlain(id);
  if (id === 'Car_Paddle_Gear' && (a.payload === 1 || a.payload === 2)) return uiText(a.payload === 1 ? 'Gear up' : 'Gear down');
  return multi && a.payload ? name + ' · ' + a.payload : name;
}

async function gameSettingsPage() {
  const p = $('#page');
  p.innerHTML = '';
  const names = Object.keys(GS_FILE);
  const [d, aids, garage, ...files] = await Promise.all([api('gamesettings?decodable=1'), api('assists', null, { quiet: true }), api('cars', null, { quiet: true }),
    ...names.map(n => api('gamesettings/read?file=' + encodeURIComponent(GS_FILE[n]), null, { quiet: true }))]);
  const data = {}, kinds = {};
  names.forEach((n, i) => { if (files[i] && files[i].ok) { data[n] = files[i].values || {}; kinds[n] = files[i].kinds || {}; } });
  if (!GS_CATALOG.some(s => s.id === gsSection)) gsSection = 'picture';

  const top = el('div', 'gs-top');
  const search = el('input');
  search.type = 'search';
  search.placeholder = uiText('Search settings…');
  search.setAttribute('aria-label', uiText('Search settings…'));
  search.value = gsQuery;
  top.append(search);
  p.append(top);
  if (d.game_running)
    p.append(el('div', 'err', uiText('The game is {0}. It rewrites these files when it exits, so changes saved now would be lost. Close it first.', '<b>' + uiText('running') + '</b>')));

  const layout = el('div', 'gs-page');
  const nav = el('nav', 'gs-nav');
  nav.setAttribute('aria-label', uiText('Game settings'));
  const body = el('div', 'gs-body');
  layout.append(nav, body);
  const bar = el('div', 'gs-bar');
  bar.hidden = true;
  p.append(layout, bar);

  const count = () => Object.values(gsEdits).reduce((n, e) => n + Object.keys(e).length, Object.keys(gsAidEdits).length);
  function paintBar() {
    const n = count();
    bar.hidden = !n;
    bar.innerHTML = '';
    if (!n) return;
    const save = el('button', 'primary', esc(uiText('Save to game')));
    save.disabled = !!d.game_running;
    save.onclick = () => saveAll(save);
    const drop = el('button', null, esc(uiText('Discard')));
    drop.onclick = () => { gsForget(); paintBar(); show(); };
    bar.append(el('span', null, esc(n === 1 ? uiText('1 change not saved') : uiText('{0} changes not saved', n))),
      el('span', 'tiny dim grow', esc(d.game_running ? uiText('Close the game to save') : uiText('A dated backup is kept first.'))), drop, save);
  }
  const gsForget = () => { Object.keys(gsEdits).forEach(k => delete gsEdits[k]); gsAidEdits = {}; };

  /* ⚠ Read again just before writing, and only what you changed is put in:
     the game may have rewritten the file since the page was opened. */
  async function saveAll(btn) {
    btn.disabled = true;
    const bad = [];
    for (const f of Object.keys(gsEdits)) {
      const file = GS_FILE[f] || f, now = await api('gamesettings/read?file=' + encodeURIComponent(file));
      const values = now && now.ok && now.values;
      if (!values || !Object.entries(gsEdits[f]).every(([path, v]) => gsPut(values, path, v))) { bad.push((now && now.error) || file); continue; }
      const r = await api('gamesettings/write', { file, values });
      if (r && r.ok) delete gsEdits[f];
      else bad.push((r && r.error) || file);
    }
    if (Object.keys(gsAidEdits).length) {
      const r = await api('assists', gsAidEdits);
      if (r && r.ok) gsAidEdits = {};
      else bad.push((r && r.error) || uiText('Driving aids'));
    }
    toast(bad.length ? uiText('Not saved: {0}', bad.join(' · ')) : uiText('Saved (a backup was kept)'), !!bad.length);
    gameSettingsPage();
  }

  function edit(it, v) {
    const e = gsEdits[it.f] = gsEdits[it.f] || {};
    const put = (path, val) => { if (val === gsGet(data[it.f], path)) delete e[path]; else e[path] = val; };
    put(it.p, v);
    // the distances the game keeps beside its preset go with it
    if (it.p === 'graphics.viewDistance.quality') {
      const at = 'graphics.viewDistance.', set = gsGet(data.video, at + 'presets.' + v.split('_').pop().toLowerCase());
      const own = gsGet(data.video, at + 'quality') === v;
      Object.keys(set || {}).forEach(k => { if (gsGet(data.video, at + k) !== undefined) { if (own) delete e[at + k]; else put(at + k, set[k]); } });
    }
    if (!Object.keys(e).length) delete gsEdits[it.f];
    paintBar();
  }

  /* One setting: its name and what it does, then its control. */
  function rowOf(name, desc) {
    const r = el('div', 'gs-row');
    const w = el('div', 'gs-what', `<b>${esc(name)}</b><span>${esc(desc || '')}</span>`);
    const c = el('div', 'gs-ctl');
    r.append(w, c);
    return [r, c, w];
  }
  function slider(name, val, step, max, unit, set) {
    const box = el('div', 'gs-num');
    const n = el('input');
    n.type = 'number'; n.step = 'any'; n.value = val;
    n.setAttribute('aria-label', name);
    if (max) {
      const s = el('input');
      s.type = 'range'; s.min = 0; s.max = Math.max(max, val); s.step = step; s.value = val;
      s.setAttribute('aria-label', name);
      s.oninput = () => { n.value = s.value; set(Number(s.value)); };
      n.oninput = () => { if (n.value !== '') { s.value = n.value; set(Number(n.value)); } };
      box.append(s);
    } else n.oninput = () => { if (n.value !== '') set(Number(n.value)); };
    box.append(n, el('span', 'u', esc(unit || '')));
    return box;
  }
  function settingRow(it) {
    const was = gsGet(data[it.f], it.p);
    // (a part the game has never written has no values to show, and writing it
    // would put zeros in the rest of it)
    if (was === undefined || was === null) return null;
    const e = gsEdits[it.f], val = e && it.p in e ? e[it.p] : was;
    const [r, c, w] = rowOf(it.name || uiText(it.n), uiText(it.d));
    const name = w.firstChild.textContent;
    const word = v => (it.k === 'sel' ? gsWord(it.e ? String(v).replace(it.e + '_', '') : String(v)) : it.k === 'sw' ? uiText(v ? 'On' : 'Off')
      : it.k === 'pct' ? gsNum(gsRound(v * 100), v * 100 % 1 ? 1 : 0) + ' %' : gsNum(gsRound(v), v % 1 ? 2 : 0) + (it.u ? ' ' + it.u : ''));
    const mark = v => {
      r.classList.toggle('changed', v !== was);
      old.textContent = v === was ? '' : uiText('It was: {0}', word(was));
    };
    const old = el('em');
    const set = v => { edit(it, v); mark(v); };
    if (['size', 'text', 'word', 'fixed'].includes(it.k)) {
      c.append(el('span', 'gs-fixed', esc(it.k === 'size' ? `${was} × ${gsGet(data[it.f], it.p2)}` : it.k === 'word' ? gsWord(String(was).replace(it.e + '_', ''))
        : typeof was === 'boolean' ? uiText(was ? 'Yes' : 'No') : typeof was === 'number' ? gsNum(gsRound(was), was % 1 ? 2 : 0) : gsPreset(was) || uiText('no data'))));
      return r;
    }
    if (it.k === 'sel') {
      const s = el('select'), full = o => (it.e ? it.e + '_' + o : o);
      const opts = it.o.split(' ').map(full);
      [was, val].forEach(v => { if (!opts.includes(v)) opts.push(v); });
      opts.forEach(v => {
        const o = el('option', null, esc(word(v)));
        o.value = v;
        const need = it.has && it.has[String(v).split('_').pop()];
        if (need && gsGet(data[it.f], need) !== true && v !== was) { o.disabled = true; o.textContent += ' · ' + uiText('not on this PC'); }
        s.append(o);
      });
      s.value = val;
      s.setAttribute('aria-label', name);
      // (the numbers of an unknown value go back as numbers)
      s.onchange = () => set(String(was) === s.value ? was : s.value);
      c.append(s);
    } else if (it.k === 'sw') {
      const b = el('input');
      b.type = 'checkbox'; b.checked = !!val;
      b.setAttribute('aria-label', name);
      b.onchange = () => set(b.checked);
      c.append(b);
    } else if (it.k === 'str') {
      const i = el('input');
      i.type = 'text'; i.value = val;
      i.setAttribute('aria-label', name);
      i.oninput = () => set(i.value);
      c.append(i);
    } else if (it.k === 'pct') {
      c.append(slider(name, gsRound(val * 100), 1, 100, '%', n => set(n === gsRound(was * 100) ? was : gsRound(n / 100))));
    } else {
      c.append(slider(name, gsRound(val), 1, 0, it.u, n => set(n === gsRound(was) ? was : (kinds[it.f] || {})[it.p] === 'whole' ? Math.round(n) : n)));
    }
    c.append(old);
    mark(val);
    return r;
  }
  function aidRows() {
    if (!aids || !aids.ok) return [];
    const make = (id, name, kind, was) => {
      const val = id in gsAidEdits ? gsAidEdits[id] : was;
      const [r, c] = rowOf(name, GS_AIDS[id] ? uiText(GS_AIDS[id]) : '');
      const old = el('em');
      const word = v => uiText(v === 'free' ? 'Free (from a preset)' : v === 'on' ? 'On' : 'Off');
      const mark = v => { r.classList.toggle('changed', v !== was); old.textContent = v === was ? '' : uiText('It was: {0}', kind === 'pct' ? was + ' %' : word(was)); };
      const set = v => { if (v === was) delete gsAidEdits[id]; else gsAidEdits[id] = v; mark(v); paintBar(); };
      if (kind === 'pct') c.append(slider(name, val, 1, 100, '%', n => set(Math.min(100, Math.max(0, Math.round(n))))));
      else if (was === 'free') {
        const s = el('select');
        ['off', 'on', 'free'].forEach(v => { const o = el('option', null, esc(word(v))); o.value = v; s.append(o); });
        s.value = val;
        s.setAttribute('aria-label', name);
        s.onchange = () => set(s.value);
        c.append(s);
      } else {
        const b = el('input');
        b.type = 'checkbox'; b.checked = val === 'on';
        b.setAttribute('aria-label', name);
        b.onchange = () => set(b.checked ? 'on' : 'off');
        c.append(b);
      }
      c.append(old);
      mark(val);
      return { node: r, q: gsNorm(name + ' ' + (GS_AIDS[id] ? uiText(GS_AIDS[id]) : '') + ' ' + id + ' assists') };
    };
    return [make('damage_pct', uiText('Damage'), 'pct', aids.damage_pct), make('stability_control', uiText('Stability control'), 'pct', aids.stability_control),
      ...(aids.toggles || []).map(x => make(x.name, uiText(x.label), 'sw', x.value))];
  }

  /* ---- keys and buttons: read, never written --------------------------- */
  function bindRows(all, only) {
    const out = [];
    const add = (device, action, how) => {
      const same = out.find(x => x.device === device && x.action === action);
      if (same) { if (!same.how.includes(how)) same.how.push(how); } else out.push({ device, action, how: [how] });
    };
    let hidden = 0;
    const kb = uiText('Keyboard');
    (only !== 'pads' && (data.keys || {}).keyboard_commands || []).forEach(k => {
      const a = gsAction(k.action, all);
      if (!a) { hidden++; return; }
      add(kb, a, [...(k.required_modifiers || []), k.key].map(gsKey));
    });
    (only !== 'keys' && (data.pads || {}).input_controllers || []).forEach(c => {
      const who = (c.controller || {}).product_name || uiText('Controller'), x = (c.controller || {}).xinput;
      (c.axii || []).forEach(a => {
        const n = gsAction({ input: a.input }, all);
        if (n) add(who, n, [x && GS_PAD_AXES[a.index] ? uiText(GS_PAD_AXES[a.index]) : uiText('Axis {0}', a.index + 1)]); else hidden++;
      });
      (c.commands || []).forEach(b => {
        const n = gsAction(b.action, all), btn = x && GS_PAD[b.index] ? uiText(GS_PAD[b.index]) : uiText('Button {0}', b.index + 1);
        if (n) add(who, n, b.require_shift ? [uiText('Shift button'), btn] : [btn]); else hidden++;
      });
    });
    out.forEach(x => { x.how = x.how.filter((h, i) => x.how.findIndex(y => y.join() === h.join()) === i); x.q = gsNorm([x.device, x.action, ...x.how.flat(), 'bindings buttons keys'].join(' ')); });
    return { rows: out, hidden };
  }
  function bindTables(rows, box) {
    [...new Set(rows.map(r => r.device))].forEach(dev => {
      box.append(el('h3', null, esc(dev)));
      const tb = el('table', 'gs-keys'), b = el('tbody');
      rows.filter(r => r.device === dev).forEach(r => b.append(el('tr', null, `<td>${esc(r.action)}</td><td>`
        + r.how.map(h => h.map(k => `<kbd>${esc(k)}</kbd>`).join(' + ')).join(`<span class="dim"> ${esc(uiText('or'))} </span>`) + '</td>')));
      tb.append(b);
      box.append(tb);
    });
  }

  /* ---- what the game keeps for each car -------------------------------- */
  const label = Object.fromEntries(((garage && garage.cars) || []).filter(c => c.model).map(c => [c.model, c.label]));
  const carName = c => label[c] || gsPlain(c.replace(/^ks_/, ''));
  function carGroups(c) {
    const put = (f, at, list) => list.map(x => ({ ...x, f, p: at + '.' + x.p }));
    const eye = gsGet(data.views, 'drivableSettings.mapCarCameraData.' + c) || {};
    return [{ head: 'Seat and display', items: put('dash', 'mapDashSettings.' + c, GS_CAR_SEAT) },
      ...(gsGet(data.mirrors, `mapCarMirrorData.${c}.mirrors`) || []).map((m, i) => ({ head: GS_CAR_SIDE[m.type] || 'Mirror', items: put('mirrors', `mapCarMirrorData.${c}.mirrors.${i}`, GS_CAR_MIRROR) })),
      { head: 'Rear camera', items: put('mirrors', `mapCarMirrorData.${c}.rearCamera`, GS_CAR_MIRROR) },
      ...(eye.positions || []).map((_, i) => ({ title: uiText('Driving view {0}', i + 1), items: [...put('views', `drivableSettings.mapCarCameraData.${c}.positions.${i}`, GS_CAR_EYE),
        ...put('views', `drivableSettings.mapCarCameraData.${c}.rotations.${i}`, GS_CAR_TILT)] }))];
  }
  const carsKept = [...new Set([...Object.keys((data.dash || {}).mapDashSettings || {}), ...Object.keys((data.mirrors || {}).mapCarMirrorData || {}), ...Object.keys(gsGet(data.views || {}, 'drivableSettings.mapCarCameraData') || {})])]
    .filter(c => !c.includes('.') && carGroups(c).some(g => g.items.some(it => gsGet(data[it.f], it.p) !== undefined))).sort((a, b) => carName(a).localeCompare(carName(b)));
  if (!carsKept.includes(gsCar)) gsCar = carsKept[0] || '';
  function carPick() {
    const s = el('select');
    s.setAttribute('aria-label', uiText('Car'));
    carsKept.forEach(c => { const o = el('option', null, esc(carName(c))); o.value = c; s.append(o); });
    s.value = gsCar;
    s.onchange = () => { gsCar = s.value; show(); };
    return s;
  }

  /* ---- everything else: what no other section shows --------------------- */
  const shown = new Set(GS_CATALOG.flatMap(s => s.groups.flatMap(g => (g.items || []).flatMap(it => [it.f + ' ' + it.p, it.f + ' ' + it.p2]))));
  const elsewhere = (f, p) => shown.has(f + ' ' + p) || GS_CATALOG.some(s => s.groups.some(g => g.list && g.list.f === f && p.startsWith(g.list.p + '.')))
    || (/(^|\.)map(DashSettings|CarMirrorData|CarCameraData)\./.test(p) && carsKept.some(c => p.includes('.' + c + '.')) && carsAll.has(f + ' ' + p));
  const carsAll = new Set(carsKept.flatMap(c => carGroups(c).flatMap(g => g.items.map(it => it.f + ' ' + it.p))));
  function restItem(f, p, k, v, name) {
    const kind = (kinds[f] || {})[p], it = { f, p, name, n: '', d: '' };
    if (GS_FIXED.test(k) || k.includes('.')) return { ...it, d: /_available$|^can_use_/.test(k) ? 'Whether this PC can use it.' : '', k: Array.isArray(kind) ? 'word' : 'fixed', e: String(v).split('_')[0] };
    if (Array.isArray(kind)) {
      const e = kind[0].split('_')[0], same = kind.every(x => x.startsWith(e + '_'));
      return { ...it, k: 'sel', e: same ? e : '', o: kind.map(x => (same ? x.slice(e.length + 1) : x)).join(' ') };
    }
    return { ...it, k: typeof v === 'boolean' ? 'sw' : typeof v === 'number' ? 'num' : kind ? 'fixed' : 'str' };
  }
  /* The values under one level, then a heading for each level below it. */
  function restOf(f, v, p, crumbs, out) {
    const items = [], below = [], list = Array.isArray(v), own = crumbs[crumbs.length - 1];
    Object.keys(v).forEach(k => {
      const x = v[k], at = p ? p + '.' + k : k;
      const name = list ? `${own} ${Number(k) + 1}` : carName(k) !== gsPlain(k) && label[k] ? carName(k) : gsName(k);
      if (x !== null && typeof x === 'object') below.push([x, at, [...crumbs, name]]);
      else if (x !== null && !elsewhere(f, at)) items.push(restItem(f, at, k, x, name));
    });
    if (items.length) out.push({ crumbs, items });
    below.forEach(b => restOf(f, ...b, out));
    return out;
  }
  async function rest(box) {
    box.append(el('p', 'dim', esc(uiText('What the game saves and is not in the sections above. Most of it is adjusted by the game itself: change something only if you know what it does.'))));
    const file = gsFile, f = names.find(n => GS_FILE[n] === file) || file;
    if (!data[f]) {
      const r = await api('gamesettings/read?file=' + encodeURIComponent(file), null, { quiet: true });
      if (r && r.ok) { data[f] = r.values || {}; kinds[f] = r.kinds || {}; }
      else { box.append(gsFilePick(d, show), el('div', 'empty', esc((r && r.error) || uiText('Could not read that')))); return; }
    }
    box.append(gsFilePick(d, show));
    if (f === 'keys' || f === 'pads') {
      box.append(el('p', 'dim', esc(uiText('To change one, use the controls page of the game: it has to hear the key or the button.'))));
      bindTables(bindRows(true, f).rows, box);
      return;
    }
    const groups = restOf(f, data[f], '', [], []);
    if (!groups.length) { box.append(el('div', 'empty', esc(uiText('All of this file is in the sections above.')))); return; }
    const find = el('input');
    find.type = 'search';
    find.placeholder = uiText('Filter this file…');
    find.setAttribute('aria-label', uiText('Filter this file…'));
    const at = el('div');
    box.append(find, at);
    const many = n => (n === 1 ? uiText('1 setting') : uiText('{0} settings', n));
    const paint = () => {
      const words = gsNorm(find.value).split(/\s+/).filter(Boolean);
      at.replaceChildren();
      const tops = [...new Set(groups.map(g => g.crumbs[0] || ''))];
      tops.forEach(top => {
        const mine = groups.filter(g => (g.crumbs[0] || '') === top).map(g => ({ ...g, items: g.items.filter(it => {
          const q = gsNorm([...g.crumbs, it.name, it.p.replace(/[._]/g, ' '), it.p.split('.').pop()].join(' '));
          return words.every(w => q.includes(w));
        }) })).filter(g => g.items.length);
        if (!mine.length) return;
        const fold = el('details', 'gs-fold', `<summary><b>${esc(top || uiText('General'))}</b><span>${esc(many(mine.reduce((n, g) => n + g.items.length, 0)))}</span></summary>`);
        // (made when it is opened: some files hold thousands)
        const fill = () => {
          if (!fold.open || fold.dataset.full) return;
          fold.dataset.full = '1';
          mine.forEach(g => {
            const rows = g.items.map(it => { const r = settingRow(it); if (r) r.title = it.p; return r; }).filter(Boolean);
            if (g.crumbs.length > 1) fold.append(el('h3', null, esc(g.crumbs.slice(1).join(' · '))));
            fold.append(...rows);
          });
        };
        fold.ontoggle = fill;
        fold.open = tops.length === 1 || !!words.length;
        fill();
        at.append(fold);
      });
      if (!at.children.length) at.append(el('div', 'empty', esc(uiText('No setting matches'))));
    };
    find.oninput = paint;
    paint();
  }

  const itemsOf = g => {
    if (!g.list) return g.items;
    return (gsGet(data[g.list.f], g.list.p) || []).map((_, i) => ({ ...g.list, p: `${g.list.p}.${i}`, name: uiText(g.list.n, i + 1) }));
  };
  const itemWords = (it, g, s) => gsNorm([it.name || uiText(it.n), it.n, uiText(it.d), g.title, g.head && uiText(g.head), g.head, uiText(s.label), s.label, it.q, it.p.split('.').pop().replace(/_/g, ' '),
    ...it.p.split('.').map(k => GS_ALSO[k])].filter(Boolean).join(' '));

  function sectionInto(s, words) {
    let any = false;
    const hit = q => !words || words.every(w => q.includes(w));
    const box = el('section', 'gs-part');
    box.append(el('h2', null, esc(uiText(s.label))));
    if (s.cars && carsKept.length) {
      if (!words) box.append(el('p', 'dim', esc(uiText('The game keeps these for each car. Only the cars you have adjusted or driven are here.'))));
      box.append(carPick());
    }
    (s.cars && gsCar ? carGroups(gsCar) : s.groups).forEach(g => {
      if (g.need && gsGet(data.video, g.need) !== true) {
        if (!words) box.append(el('h3', null, esc(uiText(g.head))), el('p', 'dim', esc(uiText(g.note))));
        return;
      }
      const rows = itemsOf(g).filter(it => hit(itemWords(it, g, s))).map(settingRow).filter(Boolean);
      if (!rows.length) return;
      any = true;
      if (g.title || g.head) box.append(el('h3', null, esc(g.title || uiText(g.head))));
      if (g.note && !g.need) box.append(el('p', 'dim', esc(uiText(g.note))));
      box.append(...rows);
    });
    if (s.aids) {
      const rows = aidRows().filter(r => hit(r.q));
      if (rows.length) { any = true; box.append(...rows.map(r => r.node)); }
      else if (!words) box.append(el('div', 'empty', esc((aids && aids.error) || uiText('unavailable'))));
      if (rows.length && !words) box.append(el('p', 'dim', esc(uiText('They are the same as in Drive > Assists, and they apply to the whole game.'))));
    }
    if (s.binds) {
      const { rows, hidden } = bindRows(), some = rows.filter(r => hit(r.q));
      if (some.length || !words) {
        any = true;
        if (!words) box.append(el('p', 'dim', esc(uiText('To change one, use the controls page of the game: it has to hear the key or the button.'))));
        if (some.length) bindTables(some, box);
        else box.append(el('div', 'empty', esc(uiText('The game has not saved any yet. Open it once and come back.'))));
        const idle = ((data.pads || {}).input_controllers || []).filter(c => !(c.commands || []).length && !(c.axii || []).length).map(c => (c.controller || {}).product_name).filter(Boolean);
        if (!words && idle.length) box.append(el('p', 'dim', esc(uiText('Seen by the game, with nothing assigned: {0}', [...new Set(idle)].join(', ')))));
        if (!words && hidden) box.append(el('p', 'dim', esc(uiText('{0} more belong to the game\'s own tools; they are in Everything else.', hidden))));
      }
    }
    if (!any && !words && (s.groups.length || s.cars)) box.append(el('div', 'empty', esc(uiText('The game has not saved any yet. Open it once and come back.'))));
    return any || !words ? box : null;
  }

  let run = 0;
  async function show() {
    const mine = ++run;
    const words = gsNorm(gsQuery).split(/\s+/).filter(Boolean);
    nav.querySelectorAll('button').forEach(b => {
      const on = !words.length && b.dataset.id === gsSection;
      b.classList.toggle('on', on);
      if (on) b.setAttribute('aria-current', 'page'); else b.removeAttribute('aria-current');
    });
    if (words.length) {
      const found = GS_CATALOG.map(s => (s.groups.length || s.binds || s.aids || (s.cars && gsCar) ? sectionInto(s, words) : null)).filter(Boolean);
      body.replaceChildren(...(found.length ? found : [el('div', 'empty', esc(uiText('No setting matches')))]));
      return;
    }
    const s = GS_CATALOG.find(x => x.id === gsSection);
    if (s.id !== 'copies' && s.id !== 'raw') { body.replaceChildren(sectionInto(s)); return; }
    const box = el('section', 'gs-part');
    box.append(el('h2', null, esc(uiText(s.label))));
    await (s.id === 'raw' ? rest(box) : gsShare(box, d));
    if (mine === run) body.replaceChildren(box);
  }
  GS_CATALOG.forEach(s => {
    const b = el('button', null, esc(uiText(s.label)));
    b.dataset.id = s.id;
    b.onclick = () => { gsSection = s.id; gsQuery = search.value = ''; show(); scroller().scrollTop = 0; };
    nav.append(b);
  });
  search.oninput = () => { gsQuery = search.value; show(); };
  paintBar();
  await show();
}

/* The file the two last sections work on. */
function gsFilePick(d, then) {
  const sel = el('select');
  sel.setAttribute('aria-label', uiText('Settings file'));
  (d.files || []).filter(f => f.decodable).forEach(f => {
    const o = el('option', null, esc(!f.label ? f.file : then ? uiText(f.label) : uiText(f.label) + ' · ' + f.file));
    o.value = f.file;
    if (f.file === gsFile) o.selected = true;
    sel.append(o);
  });
  sel.onchange = () => { gsFile = sel.value; (then || gameSettingsPage)(); };
  return sel;
}

/* Take the settings elsewhere, or go back to an earlier copy. */
async function gsShare(share, d) {
  share.append(el('p', 'dim', uiText('Saves your settings as a readable file you can take to another PC. Importing first backs up what it replaces.')));
  const srow = el('div', 'row wrap');
  srow.style.margin = '10px 0';
  const bAll = el('button', 'sm', uiText('Export all settings'));
  const bOne = el('button', 'sm', uiText('Export this file only'));
  const bImp = el('button', 'sm', uiText('Import bundle…'));
  const devs = el('label', 'row tiny dim');
  const devChk = el('input');
  devChk.type = 'checkbox';
  devs.append(devChk, document.createTextNode(uiText(' include device bindings')));
  devs.title = uiText('Bindings reference specific hardware, so they are skipped unless you ask for them');
  const bBack = el('button', 'sm', uiText('Backups of this file…'));
  srow.append(bAll, bImp, devs);
  const snote = el('div', 'tiny dim');
  const one = el('div', 'row wrap');
  one.append(bOne, bBack);
  share.append(srow, el('h3', null, esc(uiText('One file'))), gsFilePick(d), one, snote);

  function download(name, obj) {
    const blob = new Blob([JSON.stringify(obj, null, 2)],
                          { type: 'application/json' });
    const a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 4000);
  }
  const stamp = () => new Date().toISOString().slice(0, 10);

  bAll.onclick = async () => {
    snote.textContent = uiText('exporting…');
    const b = await api('gamesettings/export');
    download(`ace-settings-${stamp()}.json`, b);
    snote.textContent = uiText('exported {0} file(s)', Object.keys(b.files || {}).length)
      + (Object.keys(b.skipped || {}).length
         ? uiText(', skipped {0}', Object.keys(b.skipped).length) : '');
  };
  bOne.onclick = async () => {
    const b = await api('gamesettings/export?file=' + encodeURIComponent(gsFile));
    download(`ace-${gsFile.replace(/[^a-z0-9]+/gi, '-')}-${stamp()}.json`, b);
    snote.textContent = uiText('exported {0}', gsFile);
  };
  bImp.onclick = () => {
    const inp = document.createElement('input');
    inp.type = 'file';
    inp.accept = 'application/json,.json';
    inp.onchange = async () => {
      const f = inp.files && inp.files[0];
      if (!f) return;
      let bundle;
      try { bundle = JSON.parse(await f.text()); }
      catch (e) { toast(uiText('That file is not valid JSON'), true); return; }
      const names = Object.keys(bundle.files || {});
      if (!await ask(uiText('Apply {0} settings file(s) from {1}?\n\nWhatever they replace is backed up first.', names.length, f.name), uiText('Apply'))) return;
      const r = await api('gamesettings/import',
        { bundle, include_devices: devChk.checked });
      snote.innerHTML = r.ok
        ? esc(uiText('applied {0} file(s)', (r.applied || []).length))
          + ((r.skipped && Object.keys(r.skipped).length)
             ? esc(uiText(', skipped {0} (device bindings)', Object.keys(r.skipped).length)) : '')
        : `<b>${esc(r.error || uiText('import failed'))}</b>`;
      if (r.failed && Object.keys(r.failed).length)
        snote.innerHTML += Object.entries(r.failed).map(([f, why]) => `<div>${esc(f)}: ${esc(typeof why === 'string' ? why : (why && why.error) || uiText('Failed'))}</div>`).join('');
      toast(r.ok ? uiText('Settings imported') : uiText('Import failed'), !r.ok);
      if (r.ok) setTimeout(gameSettingsPage, 900);
    };
    inp.click();
  };
  bBack.onclick = async () => {
    const r = await api('gamesettings/backups?file=' + encodeURIComponent(gsFile));
    const list = r.backups || [];
    if (!list.length) { snote.textContent = uiText('no backups of this file yet'); return; }
    snote.innerHTML = '';
    list.forEach(b => {
      const row = el('div', 'chk',
        `<span class="name">${esc(b.name)}<div class="tiny dim">`
        + `${esc(new Date(b.mtime * 1000).toLocaleString(document.documentElement.lang))} · ${esc(uiText('{0} bytes', b.size))}</div></span>`);
      const rb = el('button', 'sm', uiText('Restore'));
      rb.onclick = async () => {
        if (!await ask(uiText('Restore {0}?', b.name), uiText('Restore'))) return;
        const res = await api('gamesettings/restore_backup',
                              { file: gsFile, name: b.name });
        toast(res.ok ? uiText('Restored') : (res.error || uiText('Failed')), !res.ok);
        if (res.ok) setTimeout(gameSettingsPage, 800);
      };
      row.append(rb);
      snote.append(row);
    });
  };

}
