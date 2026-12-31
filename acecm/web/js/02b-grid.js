/* ACECM UI - your own grid: which cars the opponents drive, and how many of
   each. One of the ordered classic scripts listed in index.html; they share
   one global scope (see 01-core.js).
   A grid is [{model, n}], kept in the pick (grid_mode 'custom'); the places
   and the drivers are given out when the race starts (drive.rs). */

const GRID_MOST = 32;
const gridTotal = grid => (grid || []).reduce((sum, g) => sum + g.n, 0);
const gridWords = grid => {
  const n = gridTotal(grid), m = grid.length;
  if (!n) return uiText('No cars yet');
  return `${n === 1 ? uiText('1 opponent') : uiText('{0} opponents', n)} · ${m === 1 ? uiText('1 model') : uiText('{0} models', m)}`;
};

/* One entry per model of the car list, which has one per preset. */
function gridCars(cars) {
  const by = new Map();
  for (const c of cars) {
    if (!c.model) continue;
    const m = by.get(c.model);
    if (m) { m.blob += ' ' + `${c.label} ${c.id}`.toLowerCase(); continue; }
    by.set(c.model, { model: c.model, id: c.id, name: c.base_label || c.label || c.model, mod: !!c.mod,
      blob: `${c.label} ${c.id} ${c.model} ${c.brand || ''}`.toLowerCase() });
  }
  return by;
}
function gridPic(c) {
  const img = el('img');
  img.loading = 'lazy';
  img.alt = '';
  img.onerror = () => { img.style.visibility = 'hidden'; };
  img.src = 'api/thumb/car?small=1&id=' + encodeURIComponent(c.model) + (c.id ? '&preset=' + encodeURIComponent(c.id) : '') + picV();
  return img;
}

/* o: {cars, grid, shuffle, fill, done(grid, shuffle)}. Every change counts at
   once: closing is not cancelling. */
function openGrid(o) {
  const cars = gridCars(o.cars);
  let grid = o.grid.map(g => ({ ...g }));
  let shuffle = !!o.shuffle;

  const veil = el('div', 'pk-veil');
  const box = el('div', 'pk-box pk-wide pk-grid');
  box.setAttribute('role', 'dialog');
  box.setAttribute('aria-label', uiText('Your grid'));
  const head = el('div', 'pk-head');
  const search = el('input');
  search.type = 'search';
  search.placeholder = uiText('Search cars…');
  const x = el('button', 'pk-x', '×');
  x.title = uiText('Close');
  head.append(el('h3', null, uiText('Your grid')), search, x);
  const body = el('div', 'grid-body');
  const lib = el('div', 'grid-lib');
  const side = el('div', 'grid-side');
  body.append(lib, side);
  box.append(head, body);
  veil.append(box);

  const room = () => GRID_MOST - gridTotal(grid);
  const add = (model, n) => {
    const k = Math.min(n, room());
    if (k <= 0) return false;
    const g = grid.find(g => g.model === model);
    if (g) g.n += k; else grid.push({ model, n: k });
    return true;
  };

  const rows = [...cars.values()].sort((a, b) => a.name.localeCompare(b.name)).map(c => {
    const r = el('button', 'drive-row grid-car');
    r.type = 'button';
    const txt = el('span', 'grow');
    txt.append(el('span', 'name', esc(c.name)), el('span', 'tiny dim', esc(c.model)));
    const n = el('b', 'grid-n');
    r.append(gridPic(c), txt);
    if (c.mod) r.append(el('span', 'pill warn', uiText('mod')));
    r.append(n);
    r.onclick = () => { if (add(c.model, 1)) paint(); else toast(uiText('The grid is full: {0} opponents', GRID_MOST), true); };
    lib.append(r);
    return { c, r, n };
  });
  const none = el('div', 'empty', uiText('No matching cars'));
  lib.append(none);
  const shown = () => rows.filter(x => !x.r.hidden);
  search.oninput = () => {
    const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
    rows.forEach(({ c, r }) => { r.hidden = !words.every(w => c.blob.includes(w)); });
    none.hidden = shown().length > 0;
  };
  search.oninput();

  const top = el('div', 'grid-head');
  const count = el('b');
  count.setAttribute('aria-live', 'polite');
  const clear = el('button', 'mini', uiText('Empty the grid'));
  clear.onclick = () => { grid = []; paint(); search.focus(); };
  top.append(count, clear);
  const list = el('div', 'grid-list');
  const foot = el('div', 'grid-foot');
  side.append(top, list, foot);

  function paint(focus) {
    count.textContent = uiText('{0} of {1} places', gridTotal(grid), GRID_MOST);
    clear.disabled = !grid.length;
    rows.forEach(({ c, n }) => { const g = grid.find(g => g.model === c.model); n.textContent = g ? '×' + g.n : ''; });
    const at = list.scrollTop;
    list.replaceChildren(...grid.map((g, i) => {
      // (a car that was removed since keeps its place, and can be taken out)
      const c = cars.get(g.model) || { model: g.model, name: g.model };
      const r = el('div', 'grid-r');
      const step = (id, label, sign, what, off) => {
        const b = el('button', 'mini', sign);
        b.type = 'button';
        b.title = label;
        b.setAttribute('aria-label', `${label}: ${c.name}`);
        b.disabled = !!off;
        b.dataset.k = id + '|' + g.model;
        b.onclick = () => { what(); paint(b.dataset.k); };
        return b;
      };
      const name = el('span', 'nm', esc(c.name));
      name.title = c.name;
      r.append(gridPic(c), name,
        step('less', uiText('One less'), '−', () => { g.n--; if (!g.n) grid.splice(i, 1); }),
        el('span', 'n', String(g.n)),
        step('more', uiText('One more'), '+', () => add(g.model, 1), room() <= 0),
        step('out', uiText('Remove'), '×', () => grid.splice(i, 1)));
      return r;
    }));
    if (!grid.length) list.append(el('div', 'empty', uiText('Press a car in the list to put it on the grid. Press it again for one more.')));
    list.scrollTop = at;
    if (focus) {
      const b = [...list.querySelectorAll('button')].find(b => b.dataset.k === focus && !b.disabled) || search;
      b.focus({ preventScroll: true });
    }
  }

  const fill = el('button', null, uiText('Fill at random'));
  fill.title = uiText('With the cars shown on the left: search first to narrow them down');
  const upTo = el('input');
  upTo.type = 'number';
  upTo.min = '1';
  upTo.max = String(GRID_MOST);
  upTo.value = String(Math.min(GRID_MOST, Math.max(gridTotal(grid), o.fill || 10)));
  upTo.setAttribute('aria-label', uiText('AI cars'));
  fill.onclick = () => {
    let left = Math.min(GRID_MOST, Math.max(1, Math.round(+upTo.value) || 1)) - gridTotal(grid);
    const from = shown().map(x => x.c.model);
    if (left <= 0) { toast(uiText('The grid already has {0}', gridTotal(grid))); return; }
    if (!from.length) { toast(uiText('No matching cars'), true); return; }
    // every car once before any comes twice
    let bag = [];
    while (left-- > 0) {
      if (!bag.length) {
        const fresh = from.filter(m => !grid.some(g => g.model === m));
        bag = [...(fresh.length ? fresh : from)];
        for (let i = bag.length - 1; i > 0; i--) { const j = Math.floor(Math.random() * (i + 1)); [bag[i], bag[j]] = [bag[j], bag[i]]; }
      }
      add(bag.pop(), 1);
    }
    paint();
  };
  const fillRow = el('div', 'row');
  fillRow.append(fill, el('span', 'dim', uiText('up to')), upTo);
  const mix = el('label', 'grid-mix');
  const mixBox = el('input');
  mixBox.type = 'checkbox';
  mixBox.checked = shuffle;
  mixBox.onchange = () => { shuffle = mixBox.checked; };
  mix.append(mixBox, el('span', null, uiText('Another starting order every time')));
  const ok = el('button', 'primary', uiText('Done'));
  foot.append(fillRow, mix, el('div', 'tiny dim', uiText("A car the game's AI cannot drive is left out, and ACECM tells you.")), ok);

  const close = () => {
    veil.remove();
    document.removeEventListener('keydown', onKey);
    o.done(grid, shuffle);
  };
  const onKey = e => { if (e.key === 'Escape') close(); };
  document.addEventListener('keydown', onKey);
  x.onclick = ok.onclick = close;
  veil.onclick = e => { if (e.target === veil) close(); };
  document.body.append(veil);
  paint();
  search.focus();
}
