/* ACECM UI - Convert. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js).

   Pick an Assetto Corsa (AC1) car or track from a picture grid, press
   Convert, and it lands in the game's mods folder ready to try. The
   converter (aceconv, bundled) runs in the background at low priority; its
   own checks run on the result before anything is installed. The technical
   bits (paths, the EVO id, the converter's output) are folded away until
   wanted. */
/* ------------------------------------------------------------- convert --- */
let cvTimer = null, cvPick = '', cvFilter = '', cvShow = 'all', cvSetupOpen = null, cvMode = 'car';
const cvPicks = { car: '', track: '' };

/* An AC1 mod archive dropped on the Convert page: unpacked into ACECM's own
   convert_sources folder (not installed anywhere) and picked, ready to
   convert. Everything else dropped here still goes to the normal install. */
function cvIsArchive(f) { return /\.(zip|7z|rar|tar|tgz|tar\.gz)$/i.test(f.name || ''); }
async function cvDropImport(files) {
  const id = dropId();
  const prog = dropProgress();
  const total = files.reduce((n, f) => n + (f.size || 0), 0);
  let done = 0;
  prog.show('Copying ' + files.map(f => f.name).join(', ') + '…');
  progClaim('local');
  try {
    for (const f of files) {
      const r = await putFile('/api/drop/part?id=' + encodeURIComponent(id) + '&name=' + encodeURIComponent(f.name), f,
        loaded => prog.set(total ? (done + loaded) / total : 0, `${f.name} - ${mb(done + loaded)} of ${mb(total)}`));
      if (!r.ok) { api('drop', { id, cancel: true }); toast(r.error || 'Upload failed', true); return; }
      done += f.size || 0;
    }
    prog.busy('Unpacking…', 'looking for Assetto Corsa cars and tracks');
    const r = await apiLong('convert/import', { id });
    if (r.error) toast(r.error, !r.ok);
    if (!r.ok) return;
    const car = (r.cars || [])[0], trk = (r.tracks || [])[0];
    const n = (r.cars || []).length + (r.tracks || []).length;
    // a car pack wins over a track in the same drop; the rest are listed too
    cvMode = car ? 'car' : 'track';
    cvPicks[cvMode] = car || trk;
    cvShow = 'all';
    cvFilter = n === 1 ? (car || trk) : '';
    // what went wrong with part of the drop is not hidden by the good news
    toast(r.error || (n === 1 ? 'Ready to convert: ' + (car || trk) : n + ' mods added - ' + (car || trk) + ' is picked'), !!r.error);
    convertPage();
  } finally {
    prog.hide();
    progRelease('local');
  }
}

async function cvAddFolder(st) {
  // ⚠ apiLong: this waits for the person in front of the folder window,
  // and api() gives up after 12 s and threw their choice away
  const r = await apiLong('pick_folder', { start: (st.extra_dirs || '').split(';').pop() || '' });
  if (!r.ok) { toast(r.error || 'Could not open the folder picker', true); return; }
  if (!r.path) return;
  const have = (st.extra_dirs || '').split(';').map(x => x.trim()).filter(Boolean);
  if (!have.some(x => x.toLowerCase() === r.path.toLowerCase())) have.push(r.path);
  const s = await api('convert/settings', { extra_dirs: have.join(';') });
  if (!s.ok) { toast(s.error || 'Could not save', true); return; }
  toast('Added ' + r.path);
  convertPage();
}

function cvCss() {
  if (document.getElementById('cv-css')) return;
  const s = document.createElement('style');
  s.id = 'cv-css';
  s.textContent = `
  .cv-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(190px,1fr));gap:10px;max-height:46vh;overflow:auto;padding:2px}
  .cv-card{border:1px solid var(--line);border-radius:8px;overflow:hidden;cursor:pointer;background:rgba(255,255,255,.02);transition:border-color .12s}
  .cv-card:hover{border-color:var(--dim)}
  .cv-card.on{border-color:var(--accent);box-shadow:0 0 0 1px var(--accent)}
  .cv-card.locked{opacity:.55;cursor:not-allowed}
  .cv-grid.tracks .cv-card.locked{cursor:pointer}
  .cv-img{aspect-ratio:16/9;background:#0006 center/cover no-repeat;position:relative;overflow:hidden}
  .cv-img > img{position:absolute;inset:0;width:100%;height:100%;object-fit:cover}
  .cv-tag{z-index:1}
  .cv-tag{position:absolute;top:6px;left:6px;font-size:10.5px;padding:2px 6px;border-radius:4px;background:#000a}
  .cv-tag.ok{color:var(--accent)} .cv-tag.bad{color:var(--red)}
  .cv-add{position:absolute;z-index:1;top:6px;right:6px;width:24px;height:24px;padding:0;border-radius:12px;border:1px solid var(--line);
    background:#000a;color:inherit;font-size:14px;line-height:1;cursor:pointer;opacity:0;transition:opacity .12s}
  .cv-card:hover .cv-add,.cv-add:focus-visible,.cv-add.in{opacity:1}
  .cv-add:hover,.cv-add.in{border-color:var(--accent);color:var(--accent)}
  .cv-queue{max-height:260px;overflow:auto;border:1px solid var(--line);border-radius:8px}
  .cv-queue > div{display:flex;gap:10px;align-items:center;padding:6px 10px;font-size:12px;border-bottom:1px solid var(--line)}
  .cv-queue > div:last-child{border-bottom:none}
  .cv-queue .n{flex:1;min-width:0}
  .cv-queue .n b,.cv-queue .n span{display:block;overflow:hidden;text-overflow:ellipsis}
  .cv-queue .s{color:var(--dim);white-space:nowrap} .cv-queue .s.done,.cv-queue .s.running{color:var(--accent)} .cv-queue .s.error{color:var(--red)}
  .cv-meta{padding:7px 9px}
  .cv-meta b{display:block;font-size:12.5px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .cv-meta span{font-size:11px;color:var(--dim)}
  .cv-chip{border:1px solid var(--line);border-radius:14px;padding:3px 10px;font-size:11.5px;cursor:pointer;background:none;color:inherit}
  .cv-chip.on{border-color:var(--accent);color:var(--accent)}
  .cv-lays{display:flex;flex-wrap:wrap;align-items:center;gap:6px 14px;margin-bottom:10px}
  .cv-lays > .tiny{flex-basis:100%}
  .cv-lay{display:inline-flex;align-items:center;gap:6px}
  .cv-lay input{width:auto;margin:0;padding:0;accent-color:var(--accent);cursor:pointer;flex:none}
  .cv-lay.off .cv-chip{opacity:.5}
  .cv-opts label{display:inline-flex;align-items:center;gap:6px;cursor:pointer}
  .cv-opts label[hidden]{display:none}
  .cv-opts input{width:auto;margin:0;padding:0;accent-color:var(--accent);flex:none}
  .cv-hero{display:flex;gap:16px;align-items:center}
  .cv-hero .cv-img{width:240px;flex:none;border-radius:8px}
  .cv-bar{height:10px;border-radius:5px;background:var(--line);overflow:hidden;margin:10px 0 6px}
  .cv-bar > div{height:100%;width:0;background:var(--accent);transition:width .5s}
  .cv-big{font-size:14px;padding:9px 22px}
  details.cv-adv summary{cursor:pointer;color:var(--dim);font-size:12px;margin-top:4px}
  .cv-banner{padding:10px 12px;border-radius:8px;border:1px solid var(--red);margin-bottom:10px}
  .cv-banner.info{border-color:var(--line,#3a4150)}
  .cv-note{padding:8px 12px;border-radius:8px;border:1px solid var(--line);margin:8px 0;font-size:12px}
  .cv-note label{display:block;margin-top:4px}
  .cv-check{margin-top:8px;font-size:12px}
  .cv-check .bad{color:var(--red)} .cv-check .ok{color:var(--accent)}
  .cv-check ul{margin:4px 0 0 18px;padding:0;max-height:9em;overflow:auto}
  .cv-tdet{margin-top:14px;display:grid;grid-template-columns:minmax(0,1fr) 220px;gap:14px}
  .cv-tdet .cv-map{width:220px;aspect-ratio:1;border-radius:8px;background:#0006 center/contain no-repeat;border:1px solid var(--line)}
  .cv-facts{display:grid;grid-template-columns:110px 1fr;gap:3px 10px;font-size:12px}
  .cv-facts > :nth-child(odd){color:var(--dim)}
  .cv-desc{font-size:12px;color:var(--dim);margin-top:8px;max-height:6.5em;overflow:auto;white-space:pre-wrap}
  .cv-files{margin-top:10px;border:1px solid var(--line);border-radius:8px;max-height:180px;overflow:auto}
  .cv-files div{display:flex;gap:8px;align-items:center;padding:4px 8px;font-size:11.5px;border-bottom:1px solid var(--line)}
  .cv-files div:last-child{border-bottom:none}
  .cv-files .n{flex:1;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .cv-files .lock{color:var(--red)} .cv-files .open{color:var(--accent)}
  .cv-src{display:flex;gap:6px;align-items:center;margin-top:10px}
  .cv-src input{flex:1}
  @media (max-width:760px){.cv-tdet{grid-template-columns:1fr}}
  `;
  document.head.append(s);
}

function cvAgo(t) {
  if (!t) return '';
  const s = Date.now() / 1000 - t;
  if (s < 90) return 'just now';
  if (s < 5400) return Math.round(s / 60) + ' min ago';
  if (s < 129600) return Math.round(s / 3600) + ' h ago';
  return Math.round(s / 86400) + ' days ago';
}

/* The converter's check (check-car / check-track), in words. */
function cvCheckBox(c) {
  const box = el('div', 'cv-check');
  if (!c) return box;
  const lines = c.lines || [];
  const errs = lines.filter(l => /^\s+ERROR /.test(l)).map(l => l.replace(/^\s+ERROR /, ''));
  const warns = lines.filter(l => /^\s+warn /.test(l)).map(l => l.replace(/^\s+warn\s+/, ''));
  box.innerHTML = 'Check: <b class="' + (c.errors ? 'bad' : 'ok') + '">' + c.errors + ' error' + (c.errors === 1 ? '' : 's') + '</b>, '
    + c.warnings + ' warning' + (c.warnings === 1 ? '' : 's');
  const items = errs.map(e => '<li class="bad">' + esc(e) + '</li>').concat(warns.map(w => '<li>' + esc(w) + '</li>'));
  if (items.length) box.append(el('ul', '', items.join('')));
  return box;
}

async function convertPage() {
  cvCss();
  const p = $('#page');
  p.innerHTML = '';
  if (cvTimer) { clearInterval(cvTimer); cvTimer = null; }
  const root = el('div');
  root.id = 'cv-root';
  p.append(root);

  const T = cvMode === 'track';
  const KIND = T ? 'tracks' : 'cars';
  cvPick = cvPicks[cvMode];
  // the first list of a big library checks every model file: not in 12 s on a slow disk
  const wait = el('div', 'tiny dim', 'Looking through your Assetto Corsa folder. The very first time this can take a minute.');
  const say = setTimeout(() => root.append(wait), 500);
  const [info, raw] = await Promise.all([api('convert'), apiLong(T ? 'convert/tracks' : 'convert/cars')]);
  clearTimeout(say);
  wait.remove();
  const cars = { ok: raw.ok, error: raw.error, cars: T ? (raw.tracks || []) : (raw.cars || []) };
  const noun = T ? 'track' : 'car';
  const st = info.settings || {}, have = info.present || {};
  const missing = Object.entries({ ac1_root: 'Assetto Corsa (the first game)', aceconv: 'the converter',
    game_content: 'Assetto Corsa EVO' }).filter(([k]) => !have[k]).map(([, v]) => v);
  if (cvSetupOpen === null) cvSetupOpen = missing.length > 0;

  // ---- problems first, in words
  if (missing.length) {
    root.append(el('div', 'cv-banner', '<b>Not ready yet.</b> Can\'t find ' + esc(missing.join(', '))
      + '. Fix the paths under <b>Setup</b> below' + (have.game_content ? '' : ' (the EVO game folder is in Settings)') + '.'));
  }
  if (info.game_running && info.game_takes) {
    root.append(el('div', 'cv-banner info', T
      ? 'The game is running. A new track goes into it when you are in the garage; one it has already is read anew the next time you load it.'
      : 'The game is running. A new car goes into it when you are in the garage. One it has already changes with the next start of the game.'));
  } else if (info.game_running) {
    root.append(el('div', 'cv-banner', T
      ? 'The game is running. Close it before installing a track - installing changes content.kspkg, which the game keeps open. (Or switch on "Add new cars and tracks while the game runs" in Settings.)'
      : 'The game is running. You can convert, but the car only shows up after a game restart, '
        + 'a car the game has open can\'t be replaced, and its saved cameras are only reset with the game closed.'));
  }

  // ---- tracks of an older ACECM that can be mended where they are
  const mend = el('div');
  root.append(mend);
  const paintMend = async () => {
    const r = await api('convert/repair');
    if (!mend.isConnected) return;
    if (r && !r.done) { setTimeout(paintMend, 2500); return; }
    const l = (r && r.tracks) || [];
    mend.innerHTML = '';
    if (!l.length) return;
    const b = el('div', 'cv-banner', `<b>${l.length === 1 ? 'One track' : l.length + ' tracks'} can be repaired</b> `
      + 'without converting again: ' + l.map(t => `${esc(t.name)} (${esc(t.faults.join(', '))})`).join('; ') + '. ');
    const go = el('button', 'sm', 'Repair');
    go.onclick = async () => {
      go.disabled = true;
      const x = await apiLong('convert/repair', {}, 120000);
      toast(x && x.ok ? (x.mended === 1 ? 'Repaired' : x.mended + ' tracks repaired') : ((x && x.error) || 'could not repair'), !(x && x.ok));
      paintMend();
    };
    b.append(go);
    mend.append(b);
  };
  if (T) paintMend();

  // ---- 1. pick a car
  const modes = el('div', 'seg');
  modes.style.marginBottom = '12px';
  for (const [k, label] of [['car', 'Cars'], ['track', 'Tracks']]) {
    const b = el('button', 'cv-chip' + (cvMode === k ? ' on' : ''), label);
    b.onclick = () => { if (cvMode !== k) { cvPicks[cvMode] = cvPick; cvMode = k; cvFilter = ''; cvShow = 'all'; convertPage(); } };
    modes.append(b);
  }
  root.append(modes);
  const pc = el('div', 'card');
  pc.innerHTML = '<h2>1 · Pick a ' + noun + '</h2>';
  const bar = el('div', 'row wrap');
  const filt = el('input');
  filt.placeholder = 'Search by name, brand or folder…';
  filt.value = cvFilter;
  filt.style.width = '300px';
  const chips = el('div', 'seg');
  const chip = (k, label) => { const b = el('button', 'cv-chip' + (cvShow === k ? ' on' : ''), label);
    b.onclick = () => { cvShow = k; chips.querySelectorAll('.cv-chip').forEach(x => x.classList.remove('on')); b.classList.add('on'); paint(); }; return b; };
  chips.append(chip('all', 'All'), chip('new', 'Not converted'), chip('done', 'Converted'));
  const addAll = el('button', 'sm', 'Queue all shown');
  addAll.title = 'Convert every ' + noun + ' in the list below, one after another';
  const count = el('span', 'tiny dim grow');
  count.style.textAlign = 'right';
  count.style.whiteSpace = 'nowrap';
  const addDir = el('button', 'sm', 'Add folder…');
  addDir.title = 'Convert ' + noun + 's that are not installed in Assetto Corsa: pick a folder of downloaded mods. '
    + 'You can also drop a mod .zip anywhere on this page.';
  addDir.onclick = () => cvAddFolder(st);
  bar.append(filt, chips, addDir, addAll, count);
  const grid = el('div', 'cv-grid' + (T ? ' tracks' : ''));
  grid.style.marginTop = '10px';
  pc.append(bar, grid);
  root.append(pc);

  // ---- 2. convert
  const cc = el('div', 'card');
  cc.innerHTML = '<h2>2 · Convert</h2>';
  const hero = el('div', 'cv-hero');
  const himg = el('div', 'cv-img');
  const hside = el('div', 'grow');
  const htitle = el('div', '', '<span class="dim">Pick a ' + noun + ' above.</span>');
  htitle.style.fontSize = '15px';
  const hsub = el('div', 'tiny dim');
  const opts = el('div', 'row wrap cv-opts');
  opts.style.margin = '10px 0';
  const cbC = el('label', 'tiny', '<input type="checkbox" checked> Put it in the game');
  const cbS = el('label', 'tiny', '<input type="checkbox"> Also in my dedicated server');
  if (T) cbS.hidden = true;
  // cars only: the converter's --upscale (its own upscaler); remembered
  const cbU = el('label', 'tiny', '<input type="checkbox" checked> Upscale low-resolution textures');
  cbU.title = 'Sharpens textures that are below the stock cars\' detail level (small liveries, decals, lamps, '
    + 'cockpit atlases, and their normal and roughness maps) with the converter\'s own upscaler, trained on car textures. '
    + 'The first conversion of a car takes a few seconds longer (about 10 without a usable graphics card) and the package is larger; later ones reuse the cache.';
  cbU.querySelector('input').checked = st.upscale !== false;
  cbU.querySelector('input').onchange = e => api('convert/settings', { upscale: e.target.checked });
  if (T) cbU.hidden = true;
  opts.append(cbC, cbS, cbU);
  // earlier conversions of the same source (the converter's legacy-id)
  const prevBox = el('div');
  const actions = el('div', 'row wrap');
  const go_ = el('button', 'primary cv-big', 'Convert');
  const later = el('button', 'cv-big', 'Add to queue');
  later.title = 'Convert it after the ones before it. The queue goes on while you do something else in ACECM.';
  const stop = el('button', 'sm', 'Stop');
  stop.hidden = true;
  const uninst = el('button', 'sm', 'Remove from the game');
  uninst.hidden = true;
  // a track converted without installing: install that build, no reconvert
  const instNow = el('button', 'sm', 'Put this build in the game');
  instNow.hidden = true;
  actions.append(go_, later, stop, uninst, instNow);
  const adv = el('details', 'cv-adv');
  adv.innerHTML = '<summary>Advanced</summary>';
  const idRow = el('div', 'row wrap');
  idRow.style.marginTop = '6px';
  const idIn = el('input');
  idIn.spellcheck = false;
  idIn.style.width = '260px';
  idRow.append(el('span', 'tiny dim', 'EVO ' + noun + ' id'), idIn,
    el('span', 'tiny dim', T ? '3-16 lower-case letters, digits and _. Converting again with the same id replaces the old one.'
      : 'ks_ + lower-case letters, digits and _, 13-37 characters. Converting again with the same id replaces the old one.'));
  adv.append(idRow);
  hside.append(htitle, hsub, opts, prevBox, actions, adv);
  hero.append(himg, hside);
  // progress
  const prog = el('div');
  prog.hidden = true;
  const pbar = el('div', 'cv-bar', '<div></div>');
  const pline = el('div', 'row');
  const pword = el('span', 'grow');
  const ptime = el('span', 'tiny dim');
  pline.append(pword, ptime);
  const pcheck = el('div');
  const det = el('details', 'cv-adv');
  det.innerHTML = '<summary>Details</summary>';
  const pre = el('pre', 'log');
  pre.style.maxHeight = '30vh';
  det.append(pre);
  prog.append(pbar, pline, pcheck, det);
  // track details: map, facts, layouts, the model files and where they are
  const tdet = el('div', 'cv-tdet');
  tdet.hidden = true;
  let tLayout = '', tSel = null, tAll = [], tSource = '', tBlocked = false, tReq = 0, pReq = 0;
  let lastId = '';
  let replaceIds = [];
  cc.append(hero, tdet, prog);
  root.append(cc);

  // ---- the queue (convertqueue.rs): cars and tracks together
  const qc = el('div', 'card');
  qc.hidden = true;
  const qhead = el('div', 'row');
  const qtitle = el('h2', 'grow');
  const qclear = el('button', 'sm', 'Clear finished');
  const qstop = el('button', 'sm', 'Stop all');
  qstop.title = 'Stops the one being converted and takes out the ones that wait';
  qhead.append(qtitle, qclear, qstop);
  const qlist = el('div', 'cv-queue');
  qc.append(qhead, qlist);
  root.append(qc);
  let queue = [], qSeen = '';
  const inQueue = c => queue.some(i => (i.kind === 'track') === T && i.folder === c.folder && (i.state === 'waiting' || i.state === 'running'));
  const qdo = async b => {
    const r = await apiLong('convert/queue', b);
    if (!r.ok && b.op !== 'add') toast(r.error || 'could not do that', true);
    poll();
    return r;
  };
  qclear.onclick = () => qdo({ op: 'clear' });
  qstop.onclick = () => qdo({ op: 'stop' });
  /* One or many to the queue. An id that is in use is asked about once for
     all of them; what can't be queued is named. */
  async function enqueue(items) {
    let r = await qdo({ op: 'add', items });
    let added = r.added || 0;
    const left = r.refused || [];
    const taken = left.filter(x => x.confirm === 'overwrite');
    const bad = left.filter(x => x.confirm !== 'overwrite');
    if (taken.length && await ask(taken.slice(0, 8).map(x => x.folder + ': ' + x.error + '.').join('\n') + (taken.length > 8 ? '\n… and ' + (taken.length - 8) + ' more.' : '')
      + '\n\nConverting replaces ' + (taken.length === 1 ? 'it' : 'them') + '. To keep both, cancel and type another id under Advanced.', 'Replace ' + (taken.length === 1 ? 'it' : 'them'))) {
      const again = new Set(taken.map(x => x.folder));
      r = await qdo({ op: 'add', items: items.filter(i => again.has(i.car || i.track)).map(i => ({ ...i, overwrite: true })) });
      added += r.added || 0;
      bad.push(...(r.refused || []));
    }
    if (bad.length) toast((added ? added + ' queued, ' + bad.length + ' not: ' : '') + bad.slice(0, 3).map(x => x.folder + ' (' + x.error + ')').join(', ') + (bad.length > 3 ? '…' : ''), true);
    else if (r.error) toast(r.error, true);
    else if (added > 1) toast(added + ' queued');
  }
  // as Convert would send it, with this page's ticks
  const asItem = c => T ? { track: c.folder, id: c.id, install: cbC.querySelector('input').checked }
    : { car: c.folder, id: c.id, install_client: cbC.querySelector('input').checked, install_server: cbS.querySelector('input').checked,
        upscale: cbU.querySelector('input').checked };
  function paintQueue(q) {
    queue = q || [];
    const waiting = queue.filter(i => i.state === 'waiting').length, open = waiting + queue.filter(i => i.state === 'running').length;
    // only what changed is drawn again: a button under the pointer stays
    const seen = JSON.stringify(queue);
    if (seen === qSeen) return;
    qSeen = seen;
    qc.hidden = !queue.length;
    const good = queue.filter(i => i.state === 'done').length, bad = queue.filter(i => i.state === 'error').length;
    qtitle.textContent = 'Queue · ' + [open ? open + ' to go' : '', good ? good + ' ready' : '', bad ? bad + ' failed' : ''].filter(Boolean).join(', ');
    qclear.hidden = open === queue.length;
    qstop.hidden = !open;
    const top = qlist.scrollTop;
    qlist.innerHTML = '';
    for (const i of queue) {
      const c = ((i.kind === 'track') === T && all.find(x => x.folder === i.folder)) || {};
      const note = i.error || (i.warnings || []).join(' · ');
      const row = el('div', '', '<div class="n"><b>' + esc(c.name || i.folder) + '</b><span class="tiny dim">' + esc(note || i.id) + '</span></div>'
        + '<span class="s ' + i.state + '">' + ({ waiting: 'Waiting', running: 'Converting…', done: 'Ready · ' + Math.round(i.secs) + ' s', error: 'Failed', cancelled: 'Stopped' })[i.state] + '</span>');
      if (i.state === 'error' || i.state === 'cancelled') {
        const b = el('button', 'sm', 'Try again');
        b.onclick = () => qdo({ op: 'retry', n: i.n });
        row.append(b);
      }
      if (i.state !== 'running') {
        const b = el('button', 'sm', '✕');
        b.title = 'Take it out of the queue';
        b.onclick = () => qdo({ op: 'remove', n: i.n });
        row.append(b);
      }
      qlist.append(row);
    }
    qlist.scrollTop = top;
    grid.querySelectorAll('.cv-card').forEach(x => { const b = x.querySelector('.cv-add'); if (b) mark(b, { folder: x.dataset.folder }); });
  }
  function mark(b, c) {
    const on = inQueue(c);
    b.classList.toggle('in', on);
    b.textContent = on ? '✓' : '+';
    b.title = on ? 'In the queue' : 'Add to the queue';
  }

  // ---- setup (folded unless something is missing)
  const sc = el('details', 'card');
  sc.open = cvSetupOpen;
  sc.ontoggle = () => { cvSetupOpen = sc.open; };
  sc.innerHTML = '<summary style="cursor:pointer"><b style="font-size:12px;letter-spacing:.09em;text-transform:uppercase;color:var(--dim)">Setup</b>'
    + ' <span class="tiny dim">' + (missing.length ? 'needs attention' : 'everything found') + '</span></summary>';
  const fields = [
    ['ac1_root', 'Assetto Corsa folder', 'Where Assetto Corsa (the first game) is installed', have.ac1_root],
    ['extra_dirs', 'Extra mod folders', 'Folders with AC1 mods that are not installed in Assetto Corsa (downloads, unzipped packs). Separate several with ;', true],
    ['out_dir', 'Work folder', 'Where converted cars and tracks are built (several hundred MB each). The converter also keeps what it builds once from your EVO install here, and its cache of upscaled textures, up to 8 GB (_aceconv); replaced conversions are kept in _replaced (see Old files below).', have.out_dir],
    ['threads', 'Threads', '0 = automatic: half of your cores, fewer when memory is short', true],
    ['memory_gb', 'Memory limit (GB)', '0 = automatic: what is free, less 2 GB for everything else', true],
  ];
  const inputs = {};
  const sg = el('div');
  sg.style.cssText = 'display:grid;grid-template-columns:170px 1fr 22px;gap:6px 10px;align-items:center;margin:10px 0';
  for (const [k, label, hint, ok] of fields) {
    const i = el('input');
    i.value = st[k] === undefined ? '' : st[k];
    i.spellcheck = false;
    i.title = hint;
    inputs[k] = i;
    const mark = el('div', '', ok ? '✓' : '✗');
    mark.style.color = ok ? 'var(--accent)' : 'var(--red)';
    sg.append(el('div', 'tiny', esc(label)), i, mark);
  }
  const row3 = (label, text, ok) => {
    const mark = el('div', '', ok ? '✓' : '✗');
    mark.style.color = ok ? 'var(--accent)' : 'var(--red)';
    sg.append(el('div', 'tiny', esc(label)), el('div', 'tiny dim', text), mark);
  };
  {
    const i = el('input');
    i.value = info.game_dir || '';
    i.placeholder = 'not found - e.g. C:\\Program Files (x86)\\Steam\\steamapps\\common\\Assetto Corsa EVO';
    i.spellcheck = false;
    i.title = 'The Assetto Corsa EVO install folder (the one holding content.kspkg). Same setting as in Settings.';
    inputs.game_dir = i;
    const mark = el('div', '', have.game_content ? '✓' : '✗');
    mark.style.color = have.game_content ? 'var(--accent)' : 'var(--red)';
    sg.append(el('div', 'tiny', 'EVO game folder'), i, mark);
  }
  row3('Converter', esc(have.aceconv ? ('aceconv' + (info.converter_rev ? ' ' + info.converter_rev : '') + ' · ' + (info.threads_why || '')) : 'missing from this build'), have.aceconv);
  row3('From your game', have.donor ? 'the donor car and templates are built'
    : 'built on the first conversion from your EVO install (a minute or two, once)', true);
  const srow = el('div', 'row wrap');
  const save = el('button', 'sm', 'Save');
  save.onclick = async () => {
    const body = {};
    for (const k in inputs) body[k] = inputs[k].value;
    const r = await api('convert/settings', body);
    if (r.ok) { toast('Saved'); convertPage(); } else toast(r.error || 'could not save', true);
  };
  srow.append(save, el('span', 'tiny dim', 'Cars go to ' + esc(info.client_mods || '?')
    + ' · server: ' + esc(info.server_mods || '?')));
  sc.append(sg, srow);
  root.append(sc);

  // ---- old files: sizes first, deleted only when asked
  const oc = el('details', 'card');
  oc.innerHTML = '<summary style="cursor:pointer"><b style="font-size:12px;letter-spacing:.09em;text-transform:uppercase;color:var(--dim)">Old files</b>'
    + ' <span class="tiny dim">what conversions leave on your disk</span></summary>';
  const obody = el('div');
  obody.style.marginTop = '10px';
  oc.append(obody);
  const osize = b => b >= 1073741824 ? (b / 1073741824).toFixed(1) + ' GB' : b >= 1048576 ? Math.round(b / 1048576) + ' MB' : Math.ceil(b / 1024) + ' KB';
  async function oldFiles() {
    obody.innerHTML = '<span class="tiny dim">Measuring…</span>';
    const r = await apiLong('convert/leftovers');
    obody.innerHTML = '';
    if (!r.ok) { obody.append(el('div', 'tiny', esc(r.error || 'could not measure'))); return; }
    const gs = r.groups.filter(g => g.count);
    if (!gs.length) { obody.append(el('div', 'tiny dim', 'Nothing to clean up.')); return; }
    const del = el('button', 'sm');
    const boxes = gs.map(g => {
      const l = el('label', 'tiny', '<input type="checkbox"' + (g.safe ? ' checked' : '') + '> ' + esc(g.label) + ' <b>' + osize(g.bytes) + '</b> ('
        + g.count + ') <span class="dim">' + esc(g.note) + '</span>');
      l.style.cssText = 'display:block;margin:4px 0';
      obody.append(l);
      const i = l.querySelector('input');
      i.style.cssText = 'width:auto;display:inline-block;vertical-align:middle;margin:0 6px 0 0';
      i.onchange = paintDel;
      return i;
    });
    const picked = () => gs.filter((g, i) => boxes[i].checked);
    function paintDel() {
      const p = picked();
      del.disabled = !p.length;
      del.textContent = p.length ? 'Delete ' + osize(p.reduce((a, g) => a + g.bytes, 0)) : 'Delete';
    }
    paintDel();
    del.onclick = async () => {
      const p = picked();
      if (!await ask('Delete these for good?\n\n' + p.map(g => '• ' + g.label + ' (' + osize(g.bytes) + '). ' + g.note).join('\n')
        + '\n\nThis can\'t be undone. Mods in the game are not touched.', 'Delete')) return;
      del.disabled = true;
      const d = await apiLong('convert/cleanup', { what: p.map(g => g.key) });
      toast(d.ok ? 'Freed ' + osize(d.freed) : (d.freed ? 'Freed ' + osize(d.freed) + ', but: ' : '') + (d.error || 'could not delete'), !d.ok);
      if (p.some(g => g.key === 'sources' || g.key === 'uninstalled') && document.getElementById('cv-root')) convertPage(); else oldFiles();
    };
    del.style.marginTop = '8px';
    obody.append(del);
  }
  oc.ontoggle = () => { if (oc.open) oldFiles(); };
  root.append(oc);

  // ---- the grid
  const all = cars.cars || [];
  const srcOf = (c, small) => '/api/convert/' + (T ? 'track_preview' : 'preview') + '?car=' + encodeURIComponent(c.folder) + (small ? '&thumb=1' : '');
  const imgOf = c => 'url("' + srcOf(c, false) + '")';
  function tagOf(c) {
    if (c.protected) return '<span class="cv-tag bad">Protected</span>';
    const l = c.last;
    if (!l) return '';
    if (!l.ok) return '<span class="cv-tag bad">Failed ' + esc(cvAgo(l.at)) + '</span>';
    return '<span class="cv-tag ok">' + ((l.installed || []).length ? 'In the game' : 'Converted') + '</span>';
  }
  function line2(c) {
    if (T) {
      const lay = (c.layouts || []).length > 1 ? (c.layouts.length + ' layouts') : '';
      return [c.country, c.length, c.pitboxes ? c.pitboxes + ' boxes' : '', lay].filter(Boolean).map(esc).join(' · ') || esc(c.folder);
    }
    return [c.year, c.power, c.class].filter(Boolean).map(esc).join(' · ') || esc(c.folder);
  }
  let shownNow = [];
  function paint() {
    const q = filt.value.trim().toLowerCase();
    cvFilter = filt.value;
    grid.innerHTML = '';
    const shown = shownNow = all.filter(c => {
      if (cvShow === 'new' && c.last && c.last.ok) return false;
      if (cvShow === 'done' && !(c.last && c.last.ok)) return false;
      return !q || [c.folder, c.name, c.brand, c.year, c.class].join(' ').toLowerCase().includes(q);
    });
    count.textContent = cars.ok ? (shown.length === all.length ? all.length + ' ' + noun + 's' : shown.length + ' of ' + all.length + ' ' + noun + 's') : (cars.error || '');
    for (const c of shown.slice(0, 300)) {
      const card = el('div', 'cv-card' + (c.folder === cvPick ? ' on' : '') + (c.protected ? ' locked' : ''));
      card.title = c.protected ? (T ? 'Protected by its author - click to see its files' : 'Protected by its author - it can\'t be converted')
        : c.folder + (c.from ? '\nfrom ' + c.from : '');
      card.dataset.folder = c.folder;
      // small cached thumbnails, loaded only when scrolled into view
      const im = el('div', 'cv-img', tagOf(c));
      const pic = document.createElement('img');
      pic.loading = 'lazy';
      pic.decoding = 'async';
      pic.alt = '';
      pic.src = srcOf(c, true);
      pic.onerror = () => pic.remove();
      im.prepend(pic);
      if (!c.protected) {
        const plus = el('button', 'cv-add');
        mark(plus, c);
        plus.onclick = e => { e.stopPropagation(); if (!inQueue(c)) enqueue([asItem(c)]); };
        plus.ondblclick = e => e.stopPropagation();
        im.append(plus);
      }
      card.append(im, el('div', 'cv-meta', '<b>' + esc(c.name || c.folder) + '</b><span>'
        + (T ? '' : esc(c.brand || '') + (c.brand ? ' · ' : '')) + line2(c) + '</span>'));
      // a protected track can still be looked at (and pointed at another copy)
      card.onclick = () => { if (T || !c.protected) pick(c); };
      card.ondblclick = () => { if (!c.protected) { pick(c); go_.click(); } };
      grid.append(card);
    }
    if (shown.length > 300) grid.append(el('div', 'tiny dim', 'Showing 300 - search to narrow it down.'));
    if (!shown.length) grid.append(el('div', 'tiny dim', 'No ' + noun + 's match.'));
  }
  /* Earlier conversions of this source under another id: offer to replace
     them (a name-only match is offered unticked - it may be someone else's
     mod of the same car). */
  function showEarlier(list, newId) {
    prevBox.innerHTML = '';
    replaceIds = [];
    const other = (list || []).filter(e => e.id !== newId);
    if (!other.length) return;
    const box = el('div', 'cv-note', '<b>Converted before</b> under another id. Replacing takes the old one out of the game'
      + (T ? ' (its rows and folder)' : ' (kept in the work folder\'s _replaced) and resets its saved cameras') + '.');
    for (const e of other) {
      const lab = el('label', 'tiny');
      const cb = document.createElement('input');
      cb.type = 'checkbox';
      cb.checked = e.strength >= 2;
      const sync = () => { replaceIds = [...prevBox.querySelectorAll('input:checked')].map(x => x.dataset.id); };
      cb.dataset.id = e.id;
      cb.onchange = sync;
      lab.append(cb, document.createTextNode(' Replace ' + e.id + ' - ' + (e.strength >= 2 ? 'same source folder' : 'same name only') + ' (' + e.why + ')'));
      box.append(lab);
    }
    prevBox.append(box);
    replaceIds = other.filter(e => e.strength >= 2).map(e => e.id);
  }
  async function pick(c) {
    cvPick = c.folder;
    cvPicks[cvMode] = c.folder;
    idIn.value = c.id || '';
    himg.style.backgroundImage = imgOf(c);
    htitle.innerHTML = '<b>' + esc(c.name || c.folder) + '</b>';
    const l = c.last;
    hsub.innerHTML = esc((T ? [c.country, c.length] : [c.brand, c.year, c.power]).filter(Boolean).join(' · '))
      + (l && l.ok ? '<br>Last converted ' + esc(cvAgo(l.at)) + ' in ' + l.secs + ' s'
        + (l.check ? ' · check: ' + l.check.errors + ' errors, ' + l.check.warnings + ' warnings' : '') : '');
    go_.textContent = l && l.ok ? 'Convert again' : 'Convert';
    grid.querySelectorAll('.cv-card').forEach(x => x.classList.toggle('on', x.dataset.folder === c.folder));
    const inGame = !!(l && (l.installed || []).length);
    lastId = (inGame && l.id) || c.id || '';
    uninst.hidden = !inGame;
    instNow.hidden = !(T && l && l.built && !inGame);
    prevBox.innerHTML = '';
    replaceIds = [];
    if (T) {
      if (c.folder !== tdet.dataset.folder) { tLayout = ''; tSource = ''; tSel = null; }
      tdet.dataset.folder = c.folder;
      trackDetails(c);
    } else {
      const req = ++pReq;
      const e = await api('convert/earlier?kind=cars&folder=' + encodeURIComponent(c.folder));
      if (req === pReq && cvPick === c.folder && e && e.ok) showEarlier(e.earlier, c.id);
    }
  }
  const mb = n => n >= 1048576 ? (n / 1048576).toFixed(0) + ' MB' : (n / 1024).toFixed(0) + ' KB';
  async function trackDetails(c) {
    const req = ++tReq;
    tBlocked = !!c.protected;
    go_.disabled = tBlocked;
    const q = 'convert/track_info?track=' + encodeURIComponent(c.folder) + (tSource ? '&source=' + encodeURIComponent(tSource) : '');
    const d = await api(q);
    if (req !== tReq || cvPick !== c.folder) return;
    tdet.hidden = false;
    tdet.innerHTML = '';
    const left = el('div'), right = el('div');
    if (!d.ok) {
      left.append(el('div', 'cv-banner', esc(d.error || 'Could not read the track')));
      if (tSource) {
        const back = el('button', 'sm', 'Use the installed track instead');
        back.onclick = () => { tSource = ''; trackDetails(c); };
        left.append(back);
      }
      tdet.append(left, right);
      tBlocked = true;
      go_.disabled = true;
      return;
    }
    showEarlier(d.earlier, c.id);
    const lays = d.layouts || [];
    if (!lays.some(x => x.layout === tLayout)) tLayout = (lays[0] || {}).layout || '';
    const cur = lays.find(x => x.layout === tLayout) || lays[0] || { ui: {} };
    const u = cur.ui || {};
    // layout picker: the tick chooses what is converted, the name previews its map and facts
    tAll = lays.map(x => x.layout);
    if (!tSel) tSel = new Set(tAll);
    if (lays.length > 1) {
      const row = el('div', 'cv-lays');
      row.append(el('span', 'tiny dim', 'Layouts to convert (click a name to preview it)'));
      for (const x of lays) {
        const item = el('span', 'cv-lay' + (tSel.has(x.layout) ? '' : ' off'));
        const cb = document.createElement('input');
        cb.type = 'checkbox';
        cb.checked = tSel.has(x.layout);
        cb.title = 'Convert this layout';
        cb.onchange = () => {
          if (cb.checked) tSel.add(x.layout);
          else if (tSel.size > 1) tSel.delete(x.layout);
          else cb.checked = true;
          item.classList.toggle('off', !cb.checked);
        };
        const b = el('button', 'cv-chip' + (x.layout === tLayout ? ' on' : ''), esc((x.ui || {}).name || x.layout));
        b.title = x.layout;
        b.onclick = () => { tLayout = x.layout; trackDetails(c); };
        item.append(cb, b);
        row.append(item);
      }
      left.append(row);
    }
    const imgQ = '?car=' + encodeURIComponent(c.folder) + (tLayout ? '&layout=' + encodeURIComponent(tLayout) : '');
    himg.style.backgroundImage = 'url("/api/convert/track_preview' + imgQ + '")';
    if (u.name) htitle.innerHTML = '<b>' + esc(u.name) + '</b>';
    const facts = el('div', 'cv-facts');
    const fact = (k, v) => { if (v) facts.append(el('div', '', esc(k)), el('div', '', esc(v))); };
    fact('Author', u.author);
    fact('Where', [u.city, u.country].filter(Boolean).join(', '));
    fact('Length', u.length);
    fact('Width', u.width);
    fact('Pit boxes', u.pitboxes);
    fact('Direction', u.run);
    fact('Version', u.version);
    fact('Tags', u.tags);
    fact('Layouts', lays.length > 1 ? lays.length + '' : '');
    fact('Model files', (d.files || []).length + ' · ' + mb(d.kn5_bytes || 0));
    fact('CSP config', d.csp_config ? 'yes (lights, materials)' : '');
    fact('Skin', d.skin_used ? d.skin_used + ' (fills in placeholder textures)' : '');
    fact('Source', d.dir);
    left.append(facts);
    if (u.description) left.append(el('div', 'cv-desc', esc(String(u.description).replace(/<br\s*\/?>/gi, '\n').replace(/<[^>]+>/g, ''))));
    // protection, in words
    const locked = d.protected_files || 0;
    tBlocked = locked > 0;
    if (locked) {
      left.append(el('div', 'cv-banner', '<b>Protected by its author.</b> ' + locked + ' of ' + d.files.length
        + ' model files are encrypted (CSP), so this copy can\'t be converted. If the author gives you an unencrypted copy, '
        + 'paste its folder under <b>Convert from</b> - or swap the files in the track folder and pick the track again.'));
    }
    // the model files, each one click from Explorer
    const fl = el('div', 'cv-files');
    for (const f of d.files || []) {
      const r = el('div');
      r.append(el('span', 'n', esc(f.name)), el('span', 'tiny dim', mb(f.size)),
        el('span', f.protected ? 'lock' : 'tiny dim', f.protected ? 'encrypted' : 'ok'));
      const o = el('button', 'sm open', 'Show');
      o.title = 'Show this file in Explorer';
      o.onclick = () => api('convert/track_open', { track: c.folder, file: f.name, source: tSource });
      r.append(o);
      fl.append(r);
    }
    left.append(fl);
    // where to convert from
    const src = el('div', 'cv-src');
    const sIn = el('input');
    sIn.placeholder = 'Convert from another copy: paste its folder (empty = the installed track)';
    sIn.value = tSource;
    sIn.spellcheck = false;
    const sUse = el('button', 'sm', 'Use');
    sUse.onclick = () => { tSource = sIn.value.trim().replace(/^"|"$/g, ''); trackDetails(c); };
    sIn.onkeydown = e => { if (e.key === 'Enter') sUse.click(); };
    const sOpen = el('button', 'sm', 'Open folder');
    sOpen.title = 'Open the track folder in Explorer';
    sOpen.onclick = () => api('convert/track_open', { track: c.folder, source: tSource });
    const sRe = el('button', 'sm', 'Re-check');
    sRe.title = 'Read the files again (after you changed them)';
    sRe.onclick = () => trackDetails(c);
    src.append(el('span', 'tiny dim', 'Convert from'), sIn, sUse, sOpen, sRe);
    left.append(src);
    // the track map
    const map = el('div', 'cv-map');
    if (cur.outline) map.style.backgroundImage = 'url("/api/convert/track_preview' + imgQ + '&outline=1")';
    else map.innerHTML = '<div class="tiny dim" style="padding:10px">No track map</div>';
    right.append(map);
    tdet.append(left, right);
    go_.disabled = tBlocked;
    go_.title = tBlocked ? 'This copy is encrypted by its author' : '';
  }
  let filtT = null;
  filt.oninput = () => { clearTimeout(filtT); filtT = setTimeout(paint, 150); };
  paint();
  const again = all.find(c => c.folder === cvPick);
  if (again) pick(again);

  // ---- actions
  const picked = () => T
    ? { track: cvPick, id: idIn.value.trim(), install: cbC.querySelector('input').checked,
        source: tSource, replace: replaceIds, layouts: tSel && tSel.size < tAll.length ? [...tSel] : [] }
    : { car: cvPick, id: idIn.value.trim(), replace: replaceIds,
        install_client: cbC.querySelector('input').checked, install_server: cbS.querySelector('input').checked,
        upscale: cbU.querySelector('input').checked };
  later.onclick = () => { if (cvPick) enqueue([picked()]); else toast('Pick a ' + noun + ' first', true); };
  addAll.onclick = async () => {
    const l = shownNow.filter(c => !c.protected && !inQueue(c));
    if (!l.length) { toast('Nothing here to queue', true); return; }
    const secs = l.reduce((n, c) => n + est(c.folder), 0);
    if (l.length > 1 && !await ask('Convert these ' + l.length + ' ' + noun + 's one after another?\n\nThat can take about '
      + (secs < 5400 ? Math.max(1, Math.round(secs / 60)) + ' minutes' : (secs / 3600).toFixed(1) + ' hours') + '. You can stop at any time.', 'Queue ' + l.length)) return;
    enqueue(l.map(asItem));
  };
  go_.onclick = async () => {
    if (!cvPick) { toast('Pick a ' + noun + ' first', true); return; }
    const send = overwrite => api(T ? 'convert/track_start' : 'convert/start', { overwrite, ...picked() });
    let r = await send(false);
    if (r.confirm === 'overwrite') {
      if (!await ask(r.error + '.\n\nConverting replaces it. To keep both, cancel and type another id under Advanced.', 'Replace it')) return;
      r = await send(true);
    }
    if (r.ok) { wasRunning = true; poll(); } else toast(r.error || 'could not start', true);
  };
  stop.onclick = () => api('convert/cancel', {});
  instNow.onclick = async () => {
    if (!lastId || !await ask('Put ' + lastId + ' in the game?\n\nThis adds it to the game\'s track list (content.kspkg, backed up first). Assetto Corsa EVO must be closed.', 'Install')) return;
    instNow.disabled = true;
    const r = await apiLong('convert/track_install', { id: lastId, replace: replaceIds });
    instNow.disabled = false;
    if (r.ok) { toast('Installed ' + lastId); convertPage(); } else toast(r.error || 'could not install', true);
  };
  uninst.onclick = async () => {
    if (!lastId || !await ask('Take ' + lastId + ' out of the game' + (T ? '' : ' (and your server)') + '?\n\nThe converted files in the work folder are kept.', 'Remove')) return;
    const r = await apiLong(T ? 'convert/track_uninstall' : 'convert/uninstall', { id: lastId });
    if (r.ok) { toast('Removed'); convertPage(); } else toast(r.error || 'could not remove', true);
  };

  // no stage output from the converter: progress is by time, against the
  // last run of this source (or a typical one)
  const est = folder => { const c = all.find(x => x.folder === folder); return (c && c.last && c.last.ok && c.last.secs) || (T ? 600 : 90); };
  let wasRunning = false, qDone = null;
  async function poll() {
    if (!document.getElementById('cv-root')) { clearInterval(cvTimer); cvTimer = null; return; }
    const s = await api('convert/status');
    if (!s.ok) return;
    const running = s.state === 'running';
    const qOpen = (s.queue || []).some(i => i.state === 'waiting' || i.state === 'running');
    paintQueue(s.queue);
    if ((running || qOpen) && !cvTimer) cvTimer = setInterval(poll, 800);
    if (!running && !qOpen && cvTimer) { clearInterval(cvTimer); cvTimer = null; }
    // one of the queue ended (the next may be running already): its tag
    const ended = (s.queue || []).filter(i => i.state === 'done' || i.state === 'error').map(i => i.n + i.state).join();
    const oneMore = qDone !== null && ended !== qDone;
    if (oneMore) relist();
    qDone = ended;
    const lines = s.lines || [];
    go_.disabled = running || (T && tBlocked);
    later.disabled = T && tBlocked;
    stop.textContent = qOpen && s.queue.some(i => i.state === 'waiting') ? 'Stop this one' : 'Stop';
    stop.hidden = !running;
    const atBottom = pre.scrollTop + pre.clientHeight >= pre.scrollHeight - 40;
    pre.textContent = lines.join(String.fromCharCode(10));
    if (atBottom) pre.scrollTop = pre.scrollHeight;
    const res = s.result || {};
    // the last job belongs to the other tab (a track while showing cars):
    // its result is not this page's
    const mine = String(s.car || '').startsWith('track:') === T;
    prog.hidden = s.state === 'idle' || (!running && !mine);
    if (!running && !mine) { wasRunning = running; return; }
    const fill = pbar.firstChild;
    pcheck.innerHTML = '';
    if (running) {
      const prep = lines.some(l => l.includes('building the donor car')) && !lines.some(l => l.startsWith('note:'));
      const snd = lines.some(l => l.includes('building the FMOD template')) && !lines.some(l => l.startsWith('note:'));
      const checking = lines.some(l => l.startsWith('ACECM: checking'));
      const what = String(s.car).startsWith('track:') ? 'track' : 'car';
      fill.style.width = (checking ? 98 : Math.min(95, s.secs / est(String(s.car).replace(/^track:/, '')) * 100)).toFixed(0) + '%';
      fill.style.background = 'var(--accent)';
      pword.innerHTML = esc(checking ? 'Checking the result' : snd ? 'Preparing the sound template from your game (first time only)'
        : prep ? 'Preparing the donor car from your game (first time only)' : 'Converting the ' + what + (mine && s.car.replace(/^track:/, '') === cvPick ? '' : ' ' + s.car.replace(/^track:/, ''))) + '…';
      ptime.textContent = s.secs.toFixed(0) + ' s';
      uninst.hidden = true;
    } else if (s.state === 'done') {
      fill.style.width = '100%';
      // a track names the folder it went to, a car "game" / "server"
      const inst = T ? ((res.installed || []).length ? ['game'] : []) : [...new Set((res.installed || []).map(x => x.to || 'game'))];
      const nm = (all.find(x => x.folder === String(s.car).replace(/^track:/, '')) || {}).name || s.car;
      const warn = (res.warnings || []).slice();
      const sizeTxt = T ? (((res.installed || [])[0] || {}).files || 0) + ' files' : ((res.size || 0) / 1048576).toFixed(0) + ' MB';
      const rep = (res.replaced || []).length ? ' Replaced ' + res.replaced.length + ' earlier file' + (res.replaced.length === 1 ? '' : 's') + '.' : '';
      const cams = res.settings_reset && (res.settings_reset.removed || []).length ? ' Saved cameras / mirrors of the old version reset.' : '';
      pword.innerHTML = '<b style="color:var(--accent)">Ready.</b> ' + esc(nm) + ' took ' + res.secs + ' s (' + sizeTxt + '). '
        + (inst.length ? 'It\'s in the ' + inst.join(' and ') + ' - start (or restart) the game and look for it in the ' + noun + ' list.'
                       : warn.length ? 'It could not be put in the game:' : 'Not put in the game - tick "Put it in the game" next time.')
        + esc(rep + cams)
        + (warn.length ? '<br><span style="color:var(--red)">' + esc(warn.join(' · ')) + '</span>' : '');
      pcheck.append(cvCheckBox(res.check));
      ptime.textContent = '';
    } else if (s.state === 'error' || s.state === 'cancelled') {
      fill.style.width = '100%';
      fill.style.background = 'var(--red)';
      const why = lines.filter(l => l.startsWith('! ')).slice(-2).map(l => l.slice(2)).join(' ');
      pword.innerHTML = s.state === 'cancelled' ? 'Stopped.' : '<b style="color:var(--red)">That didn\'t work.</b> '
        + esc(res.error || why || '') + ' <span class="tiny dim">Open Details for the full output.</span>';
      if (res.check) pcheck.append(cvCheckBox(res.check));
      ptime.textContent = '';
    }
    if (wasRunning && !running && !oneMore) relist(true);
    wasRunning = running;
  }
  /* The list again, with what was just converted. */
  async function relist(repick) {
    const c2 = await api(T ? 'convert/tracks' : 'convert/cars');
    if (!c2.ok) return;
    const was = all.find(x => x.folder === cvPick);
    all.length = 0;
    all.push(...(T ? c2.tracks : c2.cars));
    const top = grid.scrollTop;
    paint();
    grid.scrollTop = top;
    // (picking again puts the ticks and the id back: not under someone's
    // hands because another car of the queue is ready)
    const c = all.find(x => x.folder === cvPick);
    if (c && (repick || JSON.stringify(c.last) !== JSON.stringify((was || {}).last))) pick(c);
  }
  poll();
}
