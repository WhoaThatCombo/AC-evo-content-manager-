/* Assetto Corsa EVO Content Manager - UI

   The UI was one 6,600-line app.js. It is now these ordered classic
   scripts, loaded by index.html in number order, sharing ONE global scope:

     01-core        helpers, api(), toast, the live feed, job steps, strip
     02-drive       Play
     03-shared      small shared painters + the attention banner
     04-servers     Host > Servers (and the server editor)
     05-cars        Content > Cars
     06-tracks      Content > Tracks
     07-backend     Diagnostics > Lobby proxy
     08-settings    Settings
     09-content     Content > Install & share, drag-drop, the progress bar
     11-gamesettings Settings > Game settings
     12-remote      fetching content from other people's servers
     14-logs        Diagnostics > Logs
     14b-home       Home
     14c-convert    Convert
     14d-evoview    evoview > Drive / Controls / Graphics
     14f-results    Results and Championships
     14g-drivers    Drivers: bans and the allow list
     15-nav         pages, sections, router, themes - and boot (keep LAST)

   ⚠ Not ES modules, on purpose: pages call each other by bare name and the
   router rebinds them (keepPlace), which module scope would break. A
   top-level `const`/`let` is visible to every later file, so names must stay
   unique across all of them - a duplicate is a load-time SyntaxError. */
const $ = (s, r) => (r || document).querySelector(s);
const el = (t, c, h) => { const e = document.createElement(t);
  if (c) e.className = c; if (h != null) e.innerHTML = h; return e; };
const esc = s => String(s ?? '').replace(/[&<>"']/g,
  c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

/* Admin token, for an ACECM being managed from another machine.
   Taken from ?token=... the first time (so a pasted link just works), then
   kept so later navigations do not ask again. Locally there is no token and
   none is needed - the server lets loopback straight through. */
const TOKEN_KEY = 'acecm_token';
function adminToken() {
  try {
    const q = new URLSearchParams(location.search).get('token');
    if (q) {
      localStorage.setItem(TOKEN_KEY, q);
      // keep it out of the address bar and out of the back/forward history
      history.replaceState(null, '', location.pathname);
      return q;
    }
    return localStorage.getItem(TOKEN_KEY) || '';
  } catch (e) { return ''; }
}
function askForToken() {
  const t = prompt(uiText('This ACECM is managed remotely. Paste its admin token:'));
  if (!t) return false;
  try { localStorage.setItem(TOKEN_KEY, t.trim()); } catch (e) {}
  return true;
}
/* how.quiet: the caller shows what went wrong, no toast */
async function api(path, body, how) {
  const opt = body ? { method: 'POST', body: JSON.stringify(body) } : {};
  const ctrl = new AbortController();
  const t = setTimeout(() => ctrl.abort(), 12000);
  const tok = adminToken();
  const headers = tok ? { 'X-ACECM-Token': tok } : {};
  try {
    const r = await fetch('/api/' + path,
                          { ...opt, headers, signal: ctrl.signal });
    const j = await r.json().catch(() => ({ error: uiText('bad response') }));
    /* 401 means the token is missing or stale. Ask once and retry, rather
       than showing the same error on every panel of the page. */
    if (r.status === 401 && j && j.need_token) {
      if (askForToken()) return api(path, body, how);
      return j;
    }
    // confirm: the caller asks; measuring: not done yet, no error
    if (j && j.error && !j.confirm && !j.measuring && !(how && how.quiet)) toast(j.error, true);
    return j;
  } catch (e) {
    const msg = (e && e.name === 'AbortError')
      ? uiText('{0} timed out', path) : String(e && e.message || e);
    return { error: msg };
  } finally {
    clearTimeout(t);
  }
}
/* ---- the RGB theme's colours -------------------------------------------
   Moves the paused animation of redesign.css on, by the clock: smoothly
   while you use the window, slower while another one is in front, slower
   still while the game runs. Nothing runs with any other theme, or hidden. */
let _rgbT = null;
function rgbStep() {
  clearTimeout(_rgbT);
  const root = document.documentElement;
  if (root.dataset.theme !== 'rgb') { root.style.animationDelay = ''; return; }
  if (document.hidden) return;
  const calm = matchMedia('(prefers-reduced-motion:reduce)').matches;
  const loop = calm ? 60000 : 10000;
  root.style.animationDelay = '-' + (Date.now() % loop) + 'ms';
  const game = live.snap && live.snap.drive && live.snap.drive.game_running;
  _rgbT = setTimeout(rgbStep, game ? 1000 : calm || !document.hasFocus() ? 250 : 80);
}
['focus', 'blur'].forEach(e => addEventListener(e, () => rgbStep()));
document.addEventListener('visibilitychange', () => rgbStep());
let toastT;
function toast(msg, bad) {
  const t = $('#toast');
  if (!t) return;
  t.textContent = msg;
  t.style.borderLeftColor = bad ? 'var(--red)' : 'var(--accent)';
  t.classList.add('show');
  clearTimeout(toastT);
  toastT = setTimeout(() => t.classList.remove('show'), 3200);
}

/* ----------------------------------------------------------- live feed --
   ONE source of live state for the whole app: the Join/Start job and its
   steps, downloads/installs, compression, the lobby proxy and your servers.

   Pages used to poll a dozen endpoints on timers they each armed and
   disarmed themselves. A slow endpoint, or a timer that never re-armed, read
   as random flakiness - the dead Drive poll and the 12 s aborts were both
   that. Now the server pushes one snapshot over /api/events and every page
   subscribes to it.

   liveOn(fn)   - for app-wide listeners (activity strip, progress bar)
   livePage(fn) - for the current page; dropped automatically by go()
   liveKick()   - fetch a snapshot NOW (after starting something)

   If the stream dies, or never delivers (a proxy buffering it), the watchdog
   falls back to fetching snapshots, so nothing depends on SSE working. */
const live = { snap: null, subs: new Set(), es: null, lastAt: 0, skew: 0,
               started: false };
// keyed, because pages rebuild themselves: a second drivePage() must REPLACE
// its subscription, not add another one that also repaints the old nodes
const _pageSubs = new Map();
function liveOn(fn) {
  live.subs.add(fn);
  if (live.snap) { try { fn(live.snap); } catch (e) { console.warn('live', e); } }
  return () => live.subs.delete(fn);
}
function livePage(key, fn) {
  const old = _pageSubs.get(key);
  if (old) old();
  const off = liveOn(fn);
  _pageSubs.set(key, off);
  return off;
}
function livePageClear() {
  for (const off of _pageSubs.values()) { try { off(); } catch (e) {} }
  _pageSubs.clear();
}
// repaint from the last snapshot (elapsed times) without claiming the
// stream is alive - liveEmit's lastAt is what the watchdog trusts
function liveTick() {
  if (!live.snap) return;
  for (const f of [...live.subs]) {
    try { f(live.snap); } catch (e) { console.warn('live subscriber', e); }
  }
}
// the server's clock, so elapsed times do not depend on the PC agreeing
function liveNow() { return Date.now() / 1000 + live.skew; }
function liveEmit(s) {
  if (!s || !s.ok) return;
  live.snap = s;
  live.lastAt = Date.now();
  if (s.drive && s.drive.now) live.skew = s.drive.now - Date.now() / 1000;
  for (const f of [...live.subs]) {
    // ⚠ one broken subscriber must not starve the rest - and must be loud
    try { f(s); } catch (e) { console.warn('live subscriber', e); }
  }
}
async function liveKick() {
  try {
    const tok = adminToken();
    const r = await fetch('/api/events/snapshot?fresh=1',
                          { headers: tok ? { 'X-ACECM-Token': tok } : {} });
    liveEmit(await r.json());
  } catch (e) {}
}
/* Watch one background job to its end, from the live feed.
   pick(snap) -> that job's state object; running(state) -> still going?
   onDone(state) runs ONCE, only after the job was seen running, so a
   snapshot left over from the previous run cannot end this one early. */
function liveWatch(pick, running, onDone, onTick) {
  let seen = false, ended = false, off = null, first = null;
  off = liveOn(s => {
    if (ended) return;
    const st = pick(s) || {};
    if (running(st)) { seen = true; if (onTick) onTick(st); return; }
    // ⚠ a job quicker than one feed tick is never SEEN running - but its
    // finished state differs from the one we started with, so that counts
    const now = JSON.stringify(st);
    if (first === null) { first = now; if (!seen) return; }
    if (!seen && now === first) return;
    ended = true;
    setTimeout(() => off && off(), 0);
    onDone(st);
  });
  liveKick();
  return () => { ended = true; if (off) off(); };
}
/* ---- car pictures ------------------------------------------------------
   ⚠ The webview keeps an image for the whole page under the same URL, so a
   car the server REDREW (a picture pass, a garage paint change) kept its old
   picture until the app restarted. Every car picture URL carries the
   server's picture generation (picV), and pictures already on screen are
   pointed at the new one when it moves - at most every 10 s during a pass,
   so a list of 100 cars is not refetched once per car drawn. */
let picGen = 0, picAt = 0;
function picV() { return picGen ? '&v=' + picGen : ''; }
function refreshCarPics() {
  picAt = Date.now();
  document.querySelectorAll('img[src*="api/thumb/car"]').forEach(img => {
    const src = img.getAttribute('src') || '';
    if (/[?&](force|t)=/.test(src)) return;  // already a one-off URL
    img.addEventListener('load', () => { img.style.visibility = ''; }, { once: true });
    img.setAttribute('src', src.replace(/&v=\d+/, '') + picV());
  });
}
function watchPics(s) {
  const g = s && s.pic_gen;
  if (!g || g === picGen) return;
  const first = !picGen;
  picGen = g;
  if (first) return;
  const busy = s.thumbs && s.thumbs.state === 'running';
  if (!busy || Date.now() - picAt > 10000) refreshCarPics();
  else setTimeout(() => { if (Date.now() - picAt > 10000) refreshCarPics(); }, 11000);
}
function liveStart() {
  if (live.started) return;
  live.started = true;
  // EventSource cannot send headers. The server already accepts the token as
  // a cookie, which keeps it out of the stream's URL.
  const tok = adminToken();
  if (tok && /^[\w.~-]+$/.test(tok)) {
    try { document.cookie = 'acecm_token=' + tok + '; path=/; SameSite=Strict'; }
    catch (e) {}
  }
  if (typeof EventSource === 'function') {
    try {
      live.es = new EventSource('/api/events');
      live.es.onmessage = ev => {
        try { liveEmit(JSON.parse(ev.data)); } catch (e) {}
      };
    } catch (e) { live.es = null; }
  }
  // the server sends at least every 5 s; silence for 6 s means fall back
  setInterval(() => { if (Date.now() - live.lastAt > 6000) liveKick(); }, 3000);
  setInterval(liveTick, 1000);
  liveOn(paintActivity);
  liveOn(paintSideStat);
  liveOn(watchPics);
  fetch('/api/version').then(r => r.json())
    .then(v => { live.version = v && v.version; }).catch(() => {});
  // the check itself runs in the background on the app side; this only
  // reads its cached answer, so it never waits on the network
  const upd = () => fetch('/api/update/status').then(r => r.json())
    .then(u => {
      live.update = u && u.available ? u.latest : '';
      if (live.update) updatePopup(live.update);
    }).catch(() => {});
  setTimeout(upd, 30000);
  setInterval(upd, 5 * 60000);
  liveKick();
}

/* A floating card when a release is out: stays up for a few minutes unless
   dismissed. Dismissed = not shown again for that version; timed out = shown
   again next launch. The sidebar button stays either way. */
const UPD_SHOW_MS = 3 * 60000;
let _updShown = '';
function updatePopup(ver) {
  let gone = '';
  try { gone = localStorage.getItem('acecm.upd.dismissed') || ''; } catch (e) { /* no storage */ }
  if (ver === gone || ver === _updShown) return;
  _updShown = ver;
  const card = el('div', 'upd-pop');
  card.setAttribute('role', 'status');
  card.innerHTML = `<button class="upd-x" title="${esc(uiText('Dismiss'))}" aria-label="${esc(uiText('Dismiss'))}">×</button>
    <b>${esc(uiText('ACECM {0} is available', ver))}</b>
    <div class="tiny dim">${esc(uiText('You have {0}. Updating restarts ACECM.', live.version || ''))}</div>
    <div class="row"><button class="sm primary upd-go">${esc(uiText('Update'))}</button>
      <button class="sm upd-later">${esc(uiText('Later'))}</button></div>`;
  const close = (dismiss) => {
    if (dismiss) { try { localStorage.setItem('acecm.upd.dismissed', ver); } catch (e) { /* no storage */ } }
    clearTimeout(t);
    card.remove();
  };
  const t = setTimeout(() => close(false), UPD_SHOW_MS);
  card.querySelector('.upd-x').onclick = () => close(true);
  card.querySelector('.upd-later').onclick = () => close(true);
  card.querySelector('.upd-go').onclick = () => { close(false); installUpdate(ver); };
  document.body.append(card);
}

let _updBusy = false;
async function installUpdate(ver) {
  if (_updBusy) return;
  const busy = ((live.snap || {}).convert || {}).running ? '\n\n' + uiText('A conversion is running. Updating stops it, and the queue with it.') : '';
  if (!await ask(uiText('Download and install ACECM {0}? It is checked against the release signature first, then ACECM restarts.', ver) + busy, uiText('Update'))) return;
  _updBusy = true;
  toast(uiText('Downloading ACECM {0}…', ver));
  const r = await apiLong('update/apply', {});
  _updBusy = false;
  if (!r.ok) { toast(r.error || uiText('Update failed'), true); return; }
  toast(uiText('Installed - restarting'));
  await api('app/restart', {});
}

/* ---- the Join / Start job, described once for every page ------------- */
const JOB_TERMINAL = ['idle', 'launched', 'failed', 'cancelled'];
const JOB_STEP = {
  writing: uiText('Write the session'),
  entering: uiText('Check the running game'),
  launching_game: uiText('Launch the game'),
  starting_backend: uiText('Start the lobby proxy'),
  starting_server: uiText('Start your server'),
  waiting_for_menu: uiText('Wait for the main menu'),
  waiting_for_session: uiText('Wait for the session'),
  selecting_car: uiText('Set your car'),
  selecting_track: uiText('Set the track'),
  setting_conditions: uiText('Set weather, time and mode'),
  opening_sp: uiText('Open Single Player'),
  starting_session: uiText('Start the session'),
  joining: uiText('Join the server'),
  capturing_list: uiText('Fetch the public server list'),
  quitting_game: uiText('Close the game'),
  leaving_session: uiText('Back to the garage'),
};
// what usually comes next, so the list can show the road ahead dimmed
const JOB_PLAN = {
  sp: ['writing', 'launching_game', 'waiting_for_menu', 'starting_session'],
  local: ['starting_backend', 'starting_server', 'launching_game',
          'waiting_for_menu', 'selecting_car', 'joining'],
  server: ['launching_game', 'waiting_for_menu', 'selecting_car', 'joining'],
  capture: ['capturing_list'],
};
const JOB_KIND = { sp: uiText('Single player'), local: uiText('Joining your server'),
                   server: uiText('Joining'), capture: uiText('Refreshing the server list') };
function jobBusy(d) { return !!d && !JOB_TERMINAL.includes(d.phase || 'idle'); }
// Match only the startup faults from drive.rs. Keep other diagnostics verbatim.
function driveFaultText(fault) {
  if (typeof fault !== 'string' || !fault.startsWith('the game closed before ') ||
      document.documentElement.lang === 'en') return fault;
  const advice = '. OptiScaler is in the game folder: turn on "I use OptiScaler" in Settings and try again';
  const showAdvice = fault.endsWith(advice);
  const reason = showAdvice ? fault.slice(0, -advice.length) : fault;
  let message;
  switch (reason) {
    case 'the game closed before the start':
    case 'the game closed before Start':
      message = uiText('The game closed before the session started.');
      break;
    case 'the game closed before join':
    case 'the game closed before joining':
      message = uiText('The game closed before connecting to the server.');
      break;
    case 'the game closed before the list arrived':
      message = uiText('The game closed before the server list loaded.');
      break;
    default:
      return fault;
  }
  if (!showAdvice) return message;
  return message + ' ' + uiText('OptiScaler was found in the game folder. Turn on "{0}" in Settings and try again.', uiText('I use OptiScaler'));
}
function fmtSecs(s) {
  s = Math.max(0, Math.round(s));
  return s < 60 ? s + 's' : Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0');
}
// 45 s on one step is where "slow" turns into "probably stuck"
const JOB_SLOW = 45;

/* ---- sidebar status: the three things worth a glance, always visible --- */
function paintSideStat(s) {
  const box = $('#sidestat');
  if (!box) return;
  const d = s.drive || {}, px = s.proxy || {};
  const up = (s.servers || []).filter(v => v.running);
  const lines = [
    [px.up ? (px.ours === false ? 'bad' : 'ok') : 'bad',
     px.up ? (px.ours === false ? uiText('Lobby proxy · not ours') : uiText('Lobby proxy · ready'))
           : uiText('Lobby proxy · down')],
    [jobBusy(d) ? 'busy' : (d.game_running ? 'ok' : ''),
     jobBusy(d) ? uiText('Game · {0}', uiInside(JOB_STEP[d.phase] || uiText('working')))
                : (d.game_running ? uiText('Game · running') : uiText('Game · closed'))],
    [up.length ? 'ok' : '', up.length === 1 ? uiText('{0} · live', up[0].name || uiText('Server'))
                         : (up.length ? uiText('{0} servers live', up.length) : uiText('No server running'))],
  ];
  const key = JSON.stringify([lines, live.version, live.update]);
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  box.innerHTML = lines.map(([c, t]) =>
    `<div class="ln"><i class="${c}"></i><span>${esc(t)}</span></div>`).join('')
    + (live.version ? `<div class="ver">v${esc(live.version)}</div>` : '')
    + (live.update ? `<button class="sm upd-btn" data-v="${esc(live.update)}">${esc(uiText('Update to {0}', live.update))}</button>` : '');
  const ub = box.querySelector('.upd-btn');
  if (ub) ub.onclick = () => installUpdate(ub.dataset.v);
}

/* ---- activity strip: what is happening, on every page ----------------- */
let _actFailSeen = 0;
const _liveCars = {}; // name -> is it finished
let _cvOpen = false; // was the convert queue at work a moment ago?
function paintActivity(s) {
  const box = $('#activity');
  if (!box) return;
  const chips = [];
  const d = s.drive || {};
  const steps = d.steps || [];
  const cur = steps[steps.length - 1];
  if (jobBusy(d) && _page !== 'drive') {
    const t = cur ? liveNow() - cur.at : 0;
    chips.push({ cls: t > JOB_SLOW ? 'warn' : 'busy', go: 'drive',
      text: `${(JOB_KIND[d.kind] || uiText('Working'))} · `
        + `${JOB_STEP[d.phase] ? JOB_STEP[d.phase] : (d.hint || d.phase)} · ${fmtSecs(t)}` });
  } else if (d.phase === 'failed' && d.started > _actFailSeen
             && _page !== 'drive') {
    chips.push({ cls: 'bad', go: 'drive', dismiss: () => { _actFailSeen = d.started; },
      text: uiText('{0} failed: {1}', (JOB_KIND[d.kind] || uiText('Drive')), driveFaultText(d.fault) || uiText('see Drive')) });
  }
  // a conversion goes on whatever page is open: show it on the others
  const cv = s.convert || {};
  if (cv.running && _page !== 'convert') chips.push({ cls: 'busy', go: 'convert',
    text: cv.waiting ? uiText('Converting {0} · {1} waiting', cv.name, cv.waiting) : uiText('Converting {0}', cv.name) });
  if (_cvOpen && !cv.open && _page !== 'convert' && (cv.done || cv.failed)) {
    toast(cv.failed ? uiText('Convert queue finished: {0} ready, {1} failed', cv.done, cv.failed)
      : uiText('Convert queue finished: {0} ready', cv.done), !!cv.failed);
  }
  _cvOpen = !!cv.open;
  const c = s.compress || {};
  if (c.active) chips.push({ cls: 'busy', go: 'settings',
    text: c.undo ? uiText('Uncompressing the mods folder…') : uiText('Compressing the mods folder…') });
  // cars on their way into the running game (liveadd.rs)
  for (const c of s.live_cars || []) {
    const end = c.state !== 'run' && c.state !== 'wait';
    if (!end) chips.push({ cls: 'busy', go: 'cars', text: `${c.name} ${c.text}` });
    else if (_liveCars[c.name] === false) toast(`${c.name} ${c.text}`, c.state === 'failed');
    _liveCars[c.name] = end;
  }
  for (const [k, what, page] of [['thumbs', uiText('Rendering car pictures'), 'cars'],
                                 ['covers', uiText('Decoding track covers'), 'tracks']]) {
    const j = s[k] || {};
    if (j.state === 'running') chips.push({ cls: 'busy', go: page,
      text: uiText('{0} {1}/{2}', what, j.done || 0, j.total || '?') });
  }
  const px = s.proxy || {};
  if (d.game_running && px.up === false) {
    chips.push({ cls: 'bad', text: uiText('Lobby proxy is down — the in-game server list will be empty'), action: [uiText('Start it'), 'backend/ensure'] });
  } else if (d.game_running && px.up && px.ours === false) {
    chips.push({ cls: 'warn', text: uiText("The lobby proxy is serving another ACECM's servers"), action: [uiText('Use mine'), 'backend/ensure'] });
  }
  // (running servers are shown in the sidebar status card, not here)
  for (const v of s.servers || []) {
    if (v.starting) chips.push({ cls: 'busy', go: 'servers',
      text: uiText('Starting {0}…', v.name || uiText('server')) });
    else if (v.start_error) chips.push({ cls: 'bad', go: 'servers',
      text: uiText('{0} did not start: {1}', v.name || uiText('Server'), v.start_error) });
  }
  // ⚠ rebuilt only when the text changes - this runs every second
  const key = JSON.stringify(chips.map(c => [c.cls, c.text]));
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  box.innerHTML = '';
  box.hidden = !chips.length;
  for (const c of chips) {
    const b = el('div', 'act ' + c.cls);
    b.append(el('span', 'actdot'), el('span', 'acttext', esc(c.text)));
    if (c.go) { b.classList.add('link'); b.onclick = () => go(c.go); }
    if (c.action) {
      const a = el('button', 'mini', esc(c.action[0]));
      a.onclick = async ev => {
        ev.stopPropagation();
        a.disabled = true;
        const r = await api(c.action[1], {});
        toast(r.ok ? uiText('Lobby proxy started') : (r.error || uiText('failed')), !r.ok);
        liveKick();
      };
      b.append(a);
    }
    if (c.dismiss) {
      const x = el('button', 'mini ghost', '×');
      x.title = uiText('Dismiss');
      x.onclick = ev => { ev.stopPropagation(); c.dismiss(); paintActivity(live.snap); };
      b.append(x);
    }
    box.append(b);
  }
}

/* ---- the Join / Start checklist ----------------------------------------
   The job used to show one line of text. When it stalled you saw "waiting for
   the menu" and nothing else - not how long, not what came before, not what
   was next. This lists every step it has been through with its time, the one
   it is on, and the ones still ahead, and turns red on the step that failed.
   opts: { onRetry, onStop } */
function paintJobSteps(box, d, opts) {
  opts = opts || {};
  const steps = (d && d.steps) || [];
  // a finished job is kept on screen for 10 minutes, then the list goes away
  const last = steps[steps.length - 1];
  const stale = !jobBusy(d) && last && liveNow() - last.at > 600;
  if (!steps.length || stale || d.phase === 'idle') {
    if (box.dataset.key !== '') { box.dataset.key = ''; box.innerHTML = ''; }
    box.hidden = true;
    return;
  }
  box.hidden = false;
  const busy = jobBusy(d);
  const work = steps.filter(x => !JOB_TERMINAL.includes(x.phase));
  const endAt = busy ? liveNow()
    : (last && JOB_TERMINAL.includes(last.phase) ? last.at : liveNow());
  const rows = work.map((x, i) => {
    const next = work[i + 1];
    const until = next ? next.at : endAt;
    const isLast = i === work.length - 1;
    let state = 'done';
    if (isLast && busy) state = 'now';
    else if (isLast && d.phase === 'failed') state = 'bad';
    else if (isLast && d.phase === 'cancelled') state = 'stop';
    return { state, label: JOB_STEP[x.phase] ? JOB_STEP[x.phase] : x.phase, hint: x.hint || '',
             secs: until - x.at };
  });
  // the road ahead, dimmed - only while it is still moving
  const plan = JOB_PLAN[d.kind] || [];
  if (busy) {
    const seen = new Set(work.map(x => x.phase));
    const at = plan.indexOf(d.phase);
    const lastSeen = Math.max(-1, ...work.map(x => plan.indexOf(x.phase)));
    plan.slice(Math.max(at, lastSeen) + 1)
      .filter(p => !seen.has(p))
      .forEach(p => rows.push({ state: 'todo', label: JOB_STEP[p] ? JOB_STEP[p] : p,
                                hint: '', secs: null }));
  }
  const key = JSON.stringify([rows.map(r => [r.state, r.label, r.hint,
                               r.secs == null ? null : Math.round(r.secs)]),
                              d.phase, d.fault, d.hint, d.stopping]);
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  box.innerHTML = '';
  const head = el('div', 'jobhead');
  head.append(el('b', null, esc((JOB_KIND[d.kind] || uiText('Drive')))));
  const tot = work.length ? endAt - work[0].at : 0;
  head.append(el('span', 'tiny dim', fmtSecs(tot)));
  box.append(head);
  const ICON = { done: '✓', now: '', bad: '✕', stop: '■', todo: '' };
  for (const r of rows) {
    const row = el('div', 'jobstep ' + r.state);
    const slow = r.state === 'now' && r.secs > JOB_SLOW;
    if (slow) row.classList.add('slow');
    row.append(el('span', 'jobicon', ICON[r.state]),
               el('span', 'joblabel', esc(r.label)
                 + (r.hint && r.state !== 'todo'
                    ? `<span class="tiny dim"> · ${esc(r.hint)}</span>` : '')),
               el('span', 'jobtime tiny', r.secs == null ? '' : fmtSecs(r.secs)));
    box.append(row);
  }
  const cur = rows.find(r => r.state === 'now');
  if (cur && cur.secs > JOB_SLOW) {
    box.append(el('div', 'jobnote warn',
      uiText('This step is taking longer than usual. If the game is sitting on a menu, Stop and try again.')));
  }
  if (d.phase === 'failed') {
    box.append(el('div', 'jobnote bad', esc(driveFaultText(d.fault) || uiText('It stopped without saying why.'))));
  } else if (d.phase === 'launched') {
    box.append(el('div', 'jobnote ok', esc(d.hint || uiText('Done'))));
  } else if (d.phase === 'cancelled') {
    box.append(el('div', 'jobnote', uiText('Stopped.')));
  }
  const btns = el('div', 'row jobbtns');
  if (busy && opts.onStop) {
    const b = el('button', 'mini', d.stopping ? uiText('Stopping…') : uiText('Stop'));
    b.disabled = !!d.stopping;
    b.onclick = () => { b.disabled = true; opts.onStop(); };
    btns.append(b);
  }
  if ((d.phase === 'failed' || d.phase === 'cancelled') && opts.onRetry) {
    const b = el('button', 'mini primary', uiText('Try again'));
    b.onclick = () => opts.onRetry();
    btns.append(b);
  }
  if (d.phase === 'failed') {
    const b = el('button', 'mini ghost', uiText('Open logs'));
    b.onclick = () => go('logs');
    btns.append(b);
  }
  if (btns.childNodes.length) box.append(btns);
}
