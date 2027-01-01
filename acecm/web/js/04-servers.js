/* ACECM UI - servers. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* -------------------------------------------------------------- servers -- */
let editing = null;
// what a "new server" button elsewhere wants the form to open with
let _newServer = null;
// stop-functions for every log currently following, so a page rebuild or a
// navigation does not leave them polling a <pre> that is no longer on screen
let openLogTimers = [];
function stopAllLogFollows() {
  openLogTimers.forEach(fn => { try { fn(); } catch (e) {} });
  openLogTimers = [];
}

async function serversPage() {
  stopAllLogFollows();
  const [pr, trkWrap] = await Promise.all([
    api('profiles'), api('tracks'),
  ]);
  const { profiles, template, options } = pr || {};
  const trk = (trkWrap && trkWrap.tracks) || [];
  const p = $('#page');
  p.innerHTML = '';

  /* ⚠ The lobby backend is a hard dependency, not a nicety. Once ACECM has
     pointed the client at 127.0.0.1:448 it talks to nothing else, so with the
     proxy stopped the in-game Multiplayer list is EMPTY - not "missing your
     server", empty, including every public one. That reads as a broken game
     rather than a stopped helper, and it is the single most confusing state
     this app can leave the player in. Say so here, where servers are managed,
     and offer the one-click fix. Only when the client is actually patched:
     an unpatched install has no such dependency and needs no warning. */
  try {
    const be = await api('backend');
    if (be && be.client_patched && !be.listening) {
      const warn = el('div', 'card');
      warn.style.borderColor = '#b4632a';
      warn.innerHTML = '<h2>' + uiText('Lobby backend is stopped') + '</h2>'
        + '<div class="tiny">' + uiText('The game is pointed at this app for its server list, so until the backend is running') + ' <b>'
        + uiText('the in-game Multiplayer list will be empty') + '</b> ' + uiText('- your own servers and every public one. That is not a problem with the game.') + '</div>';
      const go = el('button', 'primary', uiText('Start backend'));
      go.onclick = async () => {
        go.disabled = true;
        const r = await api('backend/start', { mode: 'proxy' });
        toast(r && r.ok ? uiText('Backend started') : ((r && r.error) || uiText('Failed')),
              !(r && r.ok));
        serversPage();
      };
      warn.append(go);
      p.append(warn);
    } else if (be && be.listening) {
      /* quiet confirmation - the failure above is invisible otherwise, so
         its absence should be visible too */
      const okline = el('div', 'tiny dim',
        uiText('Lobby backend running on port {0} - the in-game server list is being served.', be.port || 448));
      okline.style.margin = '0 0 8px 2px';
      p.append(okline);
    }
  } catch (e) { /* never block the page on a status probe */ }

  // Penalties: install-wide, not per-profile - the trigger list lives inside
  // content.kspkg itself, so every profile hosted from this server shares
  // one on/off state. Shown here rather than in the per-profile editor
  // because that is exactly what it is not scoped to.
  const pc = el('div', 'card pen-card');
  const pens = await api('penalties');
  pc.innerHTML = '<h2>' + uiText('Penalties') + '</h2>';
  const pdim = el('div', 'tiny dim',
    uiText('A game update turns them on again.'));
  const prow = el('div', 'row');
  // ⚠ server only. The client/single-player switch moved to Drive > Assists,
  // where it reads as the personal setting it is.
  for (const side of ['server']) {
    const info = pens && pens[side];
    if (!info) continue;
    const isOff = info.state === 'off';
    const isOn = info.state === 'on';
    const stateText = isOff ? uiText('Off') : isOn ? uiText('On') : info.state;
    const box = el('div', 'grow');
    box.innerHTML = `<div>${uiText('Dedicated server:')} <b>${esc(stateText)}</b>
      <span class="dim">${uiText('- applies to everyone who joins')}</span></div>`;
    box.title = info.path;
    prow.append(box);
    if (isOff || isOn) {
      const btn = el('button', 'sm', isOff ? uiText('Turn on') : uiText('Turn off'));
      btn.onclick = async () => {
        const r = await api('penalties/set', { side, off: isOn });
        toast(r.ok ? uiText('Penalties now {0} ({1})', r.state || '', side)
                   : (r.error || uiText('Failed')), !r.ok);
        serversPage();
      };
      prow.append(btn);
    }
  }
  pc.append(prow, pdim);
  p.append(pc);

  const head = el('div', 'row list-head');
  head.append(el('h2', 'grow', uiText('Your servers')));
  const stopAll = el('button', '', uiText('Stop all'));
  stopAll.onclick = async () => { await api('server/stop', {}); toast(uiText('Stopped')); };
  const add = el('button', 'primary', uiText('New server'));
  add.onclick = () => { editing = { ...template }; serversPage(); };
  head.append(stopAll, add);
  p.append(el('div', 'card').appendChild(head).parentElement);

  if (_newServer) {
    editing = { ...template, ..._newServer };
    _newServer = null;
  }
  if (editing) {
    // Real choices for the two fields that used to be typed by hand: tracks
    // this machine can actually load, and the car catalogue.
    const cat = await api('cars');
    // ⚠ refresh: content changes often (imports, updates, deletions) and a
  // cached map shows tracks that are gone or misses ones just added.
  const loc = await api('browser/local?refresh=1');
    const imported = new Set(loc.tracks || []);
    const modTracks = Object.entries(loc.track_map || {})
      .filter(([, folder]) => imported.has(folder))
      .sort((a, b) => a[0].localeCompare(b[0]));
    p.append(editor(editing, trk, options || {}, { cat, modTracks }));
  }

  if (!profiles.length && !editing) {
    p.append(el('div', 'card').appendChild(
      el('div', 'empty', uiText('No server profiles yet. Create one to get going.'))).parentElement);
  }

  for (const prof of profiles) {
    const card = el('div', 'card');
    const t = trk.find(x => x.index === prof.track_index);
    // ⚠ A custom track WINS the summary. The row was built from track_index
    // alone, so a profile set to a deployed track still read as whatever stock
    // event the index happened to hold - "Watkins Glen" on a Miami server.
    // That is the same lie that made a profile look configured when it was not.
    const shown = (prof.game_mode || '').toUpperCase() === 'FREEROAM'
      ? uiText('{0} (free roam)', prof.fr_map || 'Eifel')
      : prof.custom_track
      ? uiText('{0} (deployed)', prof.custom_track)
      : (t ? t.label : uiText('track {0}', prof.track_index));
    card.innerHTML = `<div class="row"><div class="grow">
        <b>${esc(prof.name)}</b>
        <div class="tiny dim meta">${[esc(shown),
          esc(enumLabel(prof.game_mode || 'PRACTICE')),
          esc((prof.car_policy && prof.car_policy.label) || uiText('all cars')),
          esc(uiText('{0} slots', prof.max_players)),
          prof.driver_password ? uiText('password') : '',
          esc(uiText('port {0}', prof.tcp_port))].filter(Boolean).map(x => `<span>${x}</span>`).join('')}</div></div>
        <span class="pill off" data-st="${prof.id}"><i class="dot"></i>${uiText('checking')}</span>
      </div>`;
    const row = el('div', 'row wrap');
    row.style.marginTop = '10px';
    const start = el('button', 'primary sm', uiText('Start'));
    start.dataset.start = prof.id;
    // ⚠ A dedicated server takes ~30 s to bind its ports. Without visible
    // feedback people click Start again, and a second server on the same port
    // spins retrying its sockets until it exhausts memory. Disable the button
    // for the whole startup window and say what is happening.
    start.onclick = async () => {
      start.disabled = true;
      const was = start.textContent;
      let left = 30;
      start.textContent = uiText('starting… {0}s', left);
      const tick = setInterval(() => {
        left -= 1;
        start.textContent = left > 0 ? uiText('starting… {0}s', left) : uiText('starting…');
      }, 1000);
      const r = await api('server/start', { id: prof.id });
      if (!r.ok) {
        clearInterval(tick);
        start.disabled = false; start.textContent = was;
        toast(r.error || uiText('Could not start'), true);
        return;
      }
      // a start that could not apply this profile's damage % says so
      toast(r.warning ? uiText('Starting — but {0}', r.warning) : uiText('Starting — this takes about 30 seconds'), !!r.warning);
      // the live feed hands the button back the moment the server is up
      // (paintServerPills); this is only the backstop if it never comes up
      start._tick = tick;
      start._was = was;
      setTimeout(() => {
        if (!start._tick) return;
        clearInterval(start._tick); start._tick = null;
        start.disabled = false; start.textContent = was;
      }, 90000);
    };
    // ⚠ Stops THIS server, by its own pid or its own HTTP port. "Stop all" is
    // still there, but it should be a choice rather than the only option -
    // with several servers up, stopping one meant ending everyone's session.
    const stop = el('button', 'sm danger', uiText('Stop'));
    stop.title = uiText('Stop only this server');
    stop.onclick = async () => {
      stop.disabled = true;
      const r = await api('server/stop', { id: prof.id });
      stop.disabled = false;
      toast(r.ok ? uiText('Stopped {0}', prof.name) : (r.error || uiText('Could not stop')),
            !r.ok);
    };

    const edit = el('button', 'sm', uiText('Edit'));
    edit.onclick = () => { editing = { ...prof }; serversPage(); };
    /* ---- live log ---------------------------------------------------------
       This used to fetch once and paste the tail, so watching a server start
       meant clicking Logs over and over. It follows now: only the bytes
       written since the last poll come back, which is why it can run every
       couple of seconds without re-reading the file each time.

       ⚠ The timer is owned by the <pre>: a poller left running against a
       detached node would keep polling for the rest of the session. */
    const logs = el('button', 'sm', uiText('Logs'));
    const pre = el('pre', 'log');
    pre.style.display = 'none';
    let logAt = 0, logTimerId = null;

    const atBottom = () =>
      pre.scrollHeight - pre.scrollTop - pre.clientHeight < 40;

    const pullLog = async () => {
      if (!pre.isConnected) { stopLog(); return; }
      const r = await api(`server/log?id=${prof.id}&since=${logAt}`);
      if (!r) return;
      // ⚠ stick to the bottom only if the user was ALREADY there. Yanking
      // the view back down while they are reading further up is exactly what
      // makes a live log unusable.
      const follow = atBottom();
      if (r.reset) {
        pre.textContent = (r.lines || []).join('\n') || r.error || uiText('(empty)');
      } else if ((r.lines || []).length) {
        pre.textContent += (pre.textContent ? '\n' : '') + r.lines.join('\n');
      }
      logAt = r.size || logAt;
      if (follow) pre.scrollTop = pre.scrollHeight;
    };

    const stopLog = () => {
      if (logTimerId) { clearInterval(logTimerId); logTimerId = null; }
    };

    logs.onclick = async () => {
      const opening = pre.style.display === 'none';
      pre.style.display = opening ? '' : 'none';
      logs.classList.toggle('on', opening);
      if (!opening) { stopLog(); return; }
      logAt = 0;
      await pullLog();
      stopLog();
      logTimerId = setInterval(pullLog, 2000);
      openLogTimers.push(stopLog);
    };

    /* Capture the log to hand someone, without them hunting for the file or
       reading it off screen. Clipboard first - that is what actually gets
       pasted into a bug report or a Discord message - a download only when
       the clipboard is refused. Always the FULL log (since=0), independent
       of whatever the live view above has polled so far: opening this after
       a crash and getting only the tail from when you happened to click
       Logs would cut off exactly the part that explains it. */
    const capture = el('button', 'sm', uiText('Copy log'));
    capture.title = uiText('Copy the full server log, to paste into a bug report');
    capture.onclick = async () => {
      const was = capture.textContent;
      capture.disabled = true;
      capture.textContent = uiText('Copying…');
      try {
        const r = await api(`server/log?id=${prof.id}&since=0`);
        const text = (r && r.lines || []).join('\n')
          || (r && r.error) || uiText('(log is empty)');
        try {
          await navigator.clipboard.writeText(text);
          capture.textContent = uiText('Copied!');
        } catch (e) {
          const blob = new Blob([text], { type: 'text/plain' });
          const a = document.createElement('a');
          a.href = URL.createObjectURL(blob);
          a.download = `${(prof.name || 'server').replace(/[^\w-]+/g, '_')}`
                     + `-${new Date().toISOString().slice(0, 19).replace(/:/g, '-')}.log`;
          a.click();
          setTimeout(() => URL.revokeObjectURL(a.href), 4000);
          capture.textContent = uiText('Downloaded');
        }
      } catch (e) {
        toast(uiText('Could not read the log'), true);
        capture.textContent = was;
      } finally {
        setTimeout(() => { capture.disabled = false; capture.textContent = was; }, 1800);
      }
    };
    /* Send this server's content to an ACECM running ON the server box.
       ACECM already knows what the profile needs - the modded cars and the
       custom track - so this is one button rather than a file-by-file copy. */
    const send = el('button', 'sm', uiText('Send content to server'));
    send.title = uiText('Upload the mods and track this server needs to a remote ACECM (started with --headless)');
    send.onclick = async () => {
      const p = await api('push/plan', { id: prof.id });
      if (!p || !p.ok) { toast((p && p.error) || uiText('could not work out what to send'), true); return; }
      const items = [...(p.mods || []), ...(p.tracks || [])];
      if (!items.length) {
        toast(uiText('Nothing modded about this server - there is nothing to send'));
        return;
      }
      if ((p.missing || []).length) {
        toast(uiText('not installed here: {0}', p.missing.join(', ')), true);
      }
      const last = localStorage.getItem('acecm_push_base') || '';
      const base = prompt(uiText('Address of the ACECM on the server box:'), last
                          || 'http://100.x.y.z:8092');
      if (!base) return;
      localStorage.setItem('acecm_push_base', base.trim());
      const tok = prompt(uiText("That server's admin token (blank if it is this PC):"),
                         localStorage.getItem('acecm_push_token') || '');
      if (tok === null) return;
      localStorage.setItem('acecm_push_token', tok.trim());
      const list = items.map(x => '• ' + x).join('\n');
      if (!await ask(uiText('Send to {0}:\n\n{1}', base, list))) return;
      const r = await api('push/send', { id: prof.id, base: base.trim(), token: tok.trim() });
      if (!r || !r.ok) { toast((r && r.error) || uiText('could not start'), true); return; }
      toast(uiText('Sending {0} item(s) - watch the bar', items.length));
      progKick();
    };
    /* ---- shareable package -------------------------------------------
       For the person on bad internet or the far side of the world: one zip
       with this server's track and mod cars, to hand over however they like.
       It holds exactly what ACECM would have sent them over the network - no
       stock content, nothing from your other servers. */
    const packBtn = el('button', 'sm', uiText('Export package'));
    packBtn.title = uiText('Save this server’s track and car mods as one zip to share - the other person drags it onto their ACECM');
    packBtn.onclick = async () => {
      const pv = await api('pack/preview?id=' + encodeURIComponent(prof.id));
      if (!pv || !pv.ok) { toast((pv && pv.error) || uiText('could not read'), true); return; }
      if (!pv.files) {
        toast(uiText('Nothing to package - this server is all stock content'), true);
        return;
      }
      const mb = (pv.bytes / 1e6).toFixed(0);
      const what = [
        pv.tracks.length ? uiText('{0} track', pv.tracks.length) : '',
        pv.mods.length ? (pv.mods.length > 1 ? uiText('{0} car mods', pv.mods.length) : uiText('{0} car mod', pv.mods.length)) : '',
      ].filter(Boolean).join(' + ');
      const NL = String.fromCharCode(10);
      const msg = [
        uiText('Package "{0}"?', prof.name), '',
        what,
        uiText('{0} files, about {1} MB', pv.files, mb), '',
        uiText('Saved to your Downloads folder. This can take a few minutes and'),
        uiText('the progress bar will show it.'),
      ].join(NL);
      if (!await ask(msg, uiText('Build it'))) return;
      packBtn.disabled = true;
      progKick();
      const r = await apiLong('pack/build', { id: prof.id });
      packBtn.disabled = false;
      if (!r || !r.ok) { toast((r && r.error) || uiText('could not build'), true); return; }
      toast(uiText('Saved {0} ({1} MB)', r.path.split(/[\/]/).pop(), (r.bytes / 1e6).toFixed(0)));
    };
    const del = el('button', 'sm danger', uiText('Delete'));
    del.onclick = async () => {
      if (!await ask(uiText('Delete "{0}"?', prof.name))) return;
      await api('profiles/delete', { id: prof.id }); editing = null; serversPage();
    };
    const more = el('details');
    more.style.marginTop = '8px';
    more.append(el('summary', 'tiny dim',
                   uiText('Logs, share package, delete')));
    const extra = el('div', 'row wrap');
    extra.style.marginTop = '8px';
    extra.append(logs, capture, packBtn, del);
    more.append(extra, pre);
    const who = el('button', 'sm', uiText('Drivers'));
    who.onclick = () => { DRV.server = prof.id; go('drivers'); };
    row.append(start, stop, edit, who);
    if (raceMode(prof) && prof.race_duration == null)
      card.append(el('div', null, '<span class="tiny warn-text">' + uiText('This race has no length yet, and EVO does not run it like that. Open Edit, choose the lengths and save.') + '</span>'));
    card.append(row, more);
    p.append(card);

  }
  // running / stopped / clients arrive from the live feed and are painted in
  // place - no rebuild, no poll of its own
  livePage('servers', s => paintServerPills(s.servers || []));
}

/* ⚠ Look things up in the CURRENT page, not the whole document. While a
   page refreshes itself the old copy is still on screen (see bufferBegin),
   and document.querySelector finds that one first - so an update meant for
   the new page landed on the one about to be thrown away. */
function pageQ(sel) { const p = $('#page'); return p ? p.querySelector(sel) : null; }

function paintServerPills(list) {
  for (const sv of list) {
    const pill = pageQ('[data-st="' + sv.id + '"]');
    if (pill) {
      const cls = 'pill ' + (sv.running ? 'on' : 'off');
      const html = '<i class="dot"></i>' + (sv.running
        ? uiText('running') + (sv.clients != null ? uiText(' · {0} clients', sv.clients) : '')
        : uiText('stopped'));
      if (pill.className !== cls) pill.className = cls;
      if (pill.innerHTML !== html) pill.innerHTML = html;
    }
    // A start that has finished must give the button back, otherwise it stays
    // stuck on "starting… 0s" forever now that nothing rebuilds it.
    const start = pageQ('[data-start="' + sv.id + '"]');
    if (start && sv.running && start._tick) {
      clearInterval(start._tick); start._tick = null;
      start.disabled = false;
      start.textContent = start._was || uiText('Start');
    }
  }
}

/* The modes that have a race in them: the others do nothing with its settings. */
function raceMode(p) {
  return { RACE_WEEKEND: 'weekend', INSTANT_RACE: 'race' }[String(p.game_mode || '').toUpperCase()] || '';
}
const RACE_DEFAULTS = { qualify_duration: 600, warmup_duration: 300, race_by: 'TIME', race_duration: 1200, race_laps: 10, pit_stop: false, pit_window: 600, pit_tyres: true, pit_refuel: true };

function editor(prof, trk, opts, extra) {
  const c = el('div', 'card');
  c.innerHTML = `<h2>${prof.id ? uiText('Edit server') : uiText('New server')}</h2>`;

  // One field builder for every input type, so adding an option is one line.
  const mk = (parent, key, label, kind, extra) => {
    const l = el('label', 'f', `<span>${label}</span>`);
    let inp;
    if (kind === 'select') {
      inp = el('select');
      (extra || []).forEach(o => {
        const val = (o && o.value !== undefined) ? o.value : o;
        const txt = (o && o.label !== undefined) ? o.label : enumLabel(String(o));
        const op = el('option', null, esc(txt));
        op.value = val;
        if (String(val) === String(prof[key])) op.selected = true;
        inp.append(op);
      });
      inp.onchange = () => {
        const v = inp.value;
        prof[key] = (extra && extra.length && typeof extra[0] === 'object'
                     && typeof extra[0].value === 'number') ? Number(v) : v;
      };
    } else if (kind === 'bool') {
      l.className = 'ctl';
      l.innerHTML = '';
      inp = el('input'); inp.type = 'checkbox'; inp.checked = !!prof[key];
      inp.onchange = () => { prof[key] = inp.checked; };
      l.append(inp, el('span', null, esc(label)));
      parent.append(l);
      return;
    } else if (kind === 'minutes') {
      /* ⚠ EVO counts every length in seconds (its results file and log say so).
         An empty field keeps what was there. */
      inp = el('input');
      inp.type = 'number';
      inp.min = 1;
      inp.step = 'any';
      inp.value = Number(prof[key]) > 0 ? +(prof[key] / 60).toFixed(2) : '';
      inp.oninput = () => {
        const s = Math.round(Number(inp.value) * 60);
        if (s > 0) prof[key] = s;
      };
    } else {
      inp = el('input');
      inp.type = kind === 'number' ? 'number' : (kind === 'password' ? 'password' : 'text');
      if (kind === 'number' && extra) {
        inp.step = extra.step || 1;
        if (extra.min != null) inp.min = extra.min;
        if (extra.max != null) inp.max = extra.max;
      }
      inp.value = prof[key] ?? '';
      inp.oninput = () => {
        prof[key] = kind === 'number' ? Number(inp.value) : inp.value;
      };
    }
    l.append(inp);
    parent.append(l);
  };

  // ⚠ Two tiers. Nearly every server needs six fields; the other forty are
  // things you set once a year. Showing all of them flat, equally weighted, is
  // what made this page hard to read - so the rare ones fold away and the page
  // opens on what you actually came to change.
  // ⚠ Every section stays VISIBLE as a heading; the rare ones just start
  // folded. Bundling them into a single "Everything else" box hid the fact
  // that AI, weather, penalties and ports exist at all - which is worse than
  // the flat wall of fields it replaced, because now you cannot even find
  // them. One labelled fold each: scannable, and nothing is a mystery.
  const section = (title, hint, rare) => {
    const g = el('div', 'grid g2');
    g.style.margin = '6px 0 12px';
    if (!rare) {
      c.append(el('div', 'tiny dim',
        `<b style="color:var(--fg)">${esc(title)}</b>`
        + (hint ? ` — ${hint}` : '')));
      c.append(g);
      return g;
    }
    const d = el('details');
    d.style.margin = '4px 0 10px';
    d.append(el('summary', 'tiny dim',
      `<b style="color:var(--fg)">${esc(title)}</b>`
      + (hint ? ` — ${hint}` : '')));
    d.append(g);
    c.append(d);
    return g;
  };

  /* A dropdown instead of typing an id.

     ⚠ `track_label` used to be free text, and it has to match a track the
     server can actually resolve - a typo produces a server that starts and
     then cannot load its own track. The options come from YOUR tracks.table,
     so anything listed is real. */
  const trackPicker = (parent, key, label, choices, blank) => {
    const l = el('label', 'f', `<span>${label}</span>`);
    const s = el('select');
    const b = el('option', null, blank);
    b.value = '';
    s.append(b);
    choices.forEach(([name, folder]) => {
      const o = el('option', null, `${name}  (${folder})`);
      o.value = name;
      if (name === prof[key]) o.selected = true;
      s.append(o);
    });
    // a value saved before this dropdown existed must not vanish silently
    if (prof[key] && !choices.some(([n]) => n === prof[key])) {
      const o = el('option', null, uiText('{0}  (not installed here)', prof[key]));
      o.value = prof[key];
      o.selected = true;
      s.append(o);
    }
    s.onchange = () => { prof[key] = s.value; };
    l.append(s);
    parent.append(l);
  };

  let g = section(uiText('Identity'));
  mk(g, 'name', uiText('Server name'), 'text');

  /* ⚠ ONE track chooser, listing stock events and deployed tracks together.
     They are selected by different mechanisms - an index into events_*.json
     versus a name the server resolves through tracks.table - and exposing that
     as two controls let a profile hold both, with nothing saying which wins.
     That is exactly how "Highland drift" came to host Nurburgring. */
  {
    const l = el('label', 'f', '<span>' + uiText('Track / layout') + '</span>');
    const s = el('select');
    const stock = el('optgroup');
    stock.label = uiText('Stock tracks');
    // ⚠ NOT trk.forEach - trk is content.tracks(), which also carries a
    // synthetic entry per imported track (index 10000+n, so Drive's picker
    // can offer them too) alongside the real ones. Those same tracks are
    // ALSO in "Deployed tracks" below, by name, which is the only address
    // the server understands for one. Listing them here too let this exact
    // synthetic index be picked and saved as track_index with no
    // custom_track set - a number events_practice.json has maybe 40 entries
    // for, not 10000+ - so the launcher's events[EVENT_IDX] died before it
    // ever reached the CUSTOM_EVENT it needed.
    trk.filter(t => !t.mod).forEach(t => {
      const o = el('option', null, esc(t.label));
      o.value = 'idx:' + t.index;
      if (!prof.custom_track && String(t.index) === String(prof.track_index))
        o.selected = true;
      stock.append(o);
    });
    s.append(stock);
    const mods = (extra && extra.modTracks) || [];
    if (mods.length) {
      const og = el('optgroup');
      og.label = uiText('Deployed tracks');
      mods.forEach(([name, folder]) => {
        const o = el('option', null, `${name}  (${folder})`);
        o.value = 'custom:' + name;
        if (prof.custom_track === name) o.selected = true;
        og.append(o);
      });
      s.append(og);
    }
    // a track saved before this existed, or since uninstalled, must not vanish
    if (prof.custom_track && !mods.some(([n]) => n === prof.custom_track)) {
      const o = el('option', null,
                   uiText('{0}  (not installed here)', prof.custom_track));
      o.value = 'custom:' + prof.custom_track;
      o.selected = true;
      s.append(o);
    }
    s.onchange = () => {
      const v = s.value;
      if (v.startsWith('custom:')) {
        prof.custom_track = v.slice(7);
      } else {
        prof.custom_track = '';
        prof.track_index = Number(v.slice(4));
      }
    };
    l.append(s);
    g.append(l);
  }

  g = section(uiText('Session'), uiText('what the server actually runs'));
  mk(g, 'game_mode', uiText('Game mode'), 'select', opts.game_mode);
  // choosing free roam opens its settings
  g.lastChild.querySelector('select').addEventListener('change', e => {
    const f = c.querySelector('details.fr-fold');
    if (f && e.target.value === 'FREEROAM') f.open = true;
    // a new server starts with a practice of nearly three hours: too long before a race
    if (!prof.id && raceMode(prof) === 'weekend' && Number(prof.practice_duration) === 9999) {
      prof.practice_duration = 900;
      practice.value = 15;
    }
    paintRace();
  });
  mk(g, 'session_type', uiText('Listing type'), 'select', opts.session_type);
  g.lastChild.querySelector('select').className = 'session-type';
  mk(g, 'practice_duration', uiText('Session duration (min)'), 'minutes');
  const practice = g.lastChild.querySelector('input');
  mk(g, 'max_players', uiText('Player slots'), 'number');
  mk(g, 'cycle', uiText('Cycle sessions'), 'bool');

  /* A race. The server takes the lengths of every session, or refuses the whole
     event; the pit stop is one window in the middle of a race over a time
     (serverproc.rs). Shown only for the modes that have a race. */
  for (const k in RACE_DEFAULTS) if (prof[k] == null) prof[k] = RACE_DEFAULTS[k];
  const raceGrid = section(uiText('Race'), uiText('a race weekend runs the practice above, then these'));
  const raceHead = raceGrid.previousElementSibling;
  mk(raceGrid, 'qualify_duration', uiText('Qualifying (min)'), 'minutes');
  mk(raceGrid, 'warmup_duration', uiText('Warm-up (min)'), 'minutes');
  const before = [...raceGrid.children];
  mk(raceGrid, 'race_by', uiText('Race type'), 'select', [{ value: 'TIME', label: uiText('Minutes') }, { value: 'LAPS', label: uiText('Laps') }]);
  mk(raceGrid, 'race_duration', uiText('Race (minutes)'), 'minutes');
  const byTime = raceGrid.lastChild;
  mk(raceGrid, 'race_laps', uiText('Race (laps)'), 'number', { min: 1, max: 999 });
  const byLaps = raceGrid.lastChild;
  mk(raceGrid, 'pit_stop', uiText('Mandatory pit stop'), 'bool');
  const pitOn = raceGrid.lastChild;
  pitOn.style.gridColumn = '1/-1';
  mk(raceGrid, 'pit_window', uiText('Pit window (min)'), 'minutes');
  const pitWin = raceGrid.lastChild;
  const pitMore = el('div');
  mk(pitMore, 'pit_tyres', uiText('All four tyres must be changed'), 'bool');
  mk(pitMore, 'pit_refuel', uiText('The car must be refuelled'), 'bool');
  const pitNote = el('div', 'tiny dim pit-note');
  pitNote.style.gridColumn = '1/-1';
  raceGrid.append(pitMore, pitNote);
  function paintRace() {
    const mode = raceMode(prof), timed = prof.race_by !== 'LAPS', len = (Number(prof.race_duration) || 0) / 60;
    const show = (x, yes) => { x.style.display = yes ? '' : 'none'; };
    show(raceHead, mode); show(raceGrid, mode);
    before.forEach(x => show(x, mode === 'weekend'));
    show(byTime, timed); show(byLaps, !timed);
    const can = timed && len >= 20, pit = can && prof.pit_stop;
    show(pitOn, can); show(pitWin, pit); show(pitMore, pit);
    const win = Math.min(len, Math.max(1, (Number(prof.pit_window) || 0) / 60)), at = n => n.toLocaleString(document.documentElement.lang, { maximumFractionDigits: 1 });
    pitNote.textContent = !timed ? uiText('A mandatory pit stop needs a race over minutes: EVO places its window by the length of the race.')
      : !can ? uiText('A mandatory pit stop needs a race of at least 20 minutes.')
      : pit ? uiText('Every driver has to make one stop between minute {0} and {1} of the race. Whoever does not is disqualified at the finish.', at((len - win) / 2), at((len + win) / 2)) : '';
    show(pitNote, pitNote.textContent);
  }
  raceGrid.addEventListener('input', paintRace);
  raceGrid.addEventListener('change', paintRace);
  paintRace();

  // Free roam hosts the Eifel map from events_freeroam.json; the track
  // picker above does not apply to it.
  // what the server does with nothing set, so that the form says the same
  const frDefaults = { fr_collisions: true, fr_traffic: 'Medium', fr_traffic_mode: 'Standard', fr_experience: 'Realistic', fr_spawn: 0 };
  for (const k in frDefaults) if (prof[k] == null) prof[k] = frDefaults[k];
  g = section(uiText('Free roam'), uiText('used when Game mode is Free roam, instead of the track above'),
              (prof.game_mode || '').toUpperCase() !== 'FREEROAM');
  if (g.closest('details')) g.closest('details').classList.add('fr-fold');
  /* The map: Eifel, or any map installed here. Each has its own places to
     start from, and only some have roads for the traffic. */
  {
    const l = el('label', 'f', '<span>' + uiText('Map') + '</span>');
    const s = el('select');
    const add = (v, lab) => {
      const o = el('option', null, esc(lab));
      o.value = v;
      if (v === (prof.fr_map || '')) o.selected = true;
      s.append(o);
    };
    add('', uiText('Eifel (the game\'s own)'));
    const mods = (extra && extra.modTracks) || [];
    mods.forEach(([name]) => add(name, name));
    if (prof.fr_map && !mods.some(([n]) => n === prof.fr_map))
      add(prof.fr_map, uiText('{0}  (not installed here)', prof.fr_map));
    l.append(s);
    const pl = el('label', 'f', '<span>' + uiText('Start place') + '</span>');
    const ps = el('select');
    ps.onchange = () => { prof.fr_spawn = Number(ps.value); };
    pl.append(ps);
    const note = el('div', 'tiny dim');
    note.style.gridColumn = '1/-1';
    const paint = async () => {
      const m = prof.fr_map ? await api('freeroam/map?track=' + encodeURIComponent(prof.fr_map))
        : { ok: true, spawns: opts.fr_spawn || [], traffic: true };
      ps.innerHTML = '';
      (m.spawns || []).forEach((n, i) => {
        const o = el('option', null, esc(n));
        o.value = i;
        if (i === Number(prof.fr_spawn || 0)) o.selected = true;
        ps.append(o);
      });
      note.textContent = !m.ok ? (m.error || uiText('This map cannot host free roam'))
        : prof.fr_map ? uiText('Everyone who joins needs this map installed.')
          + (m.traffic ? '' : uiText(' It has no roads for traffic, so there is none.')) : '';
      note.style.display = note.textContent ? '' : 'none';
    };
    s.onchange = () => { prof.fr_map = s.value; prof.fr_spawn = 0; paint(); };
    g.append(l, pl, note);
    paint();
  }
  mk(g, 'fr_traffic', uiText('Traffic'), 'select',
     (opts.fr_traffic || []).map(v => ({ value: v, label: uiText(v) })));
  mk(g, 'fr_traffic_mode', uiText('Traffic mix'), 'select',
     (opts.fr_traffic_mode || []).map(v => ({ value: v, label: v === 'Realistic' ? uiText('Realistic (time of day and weekday)') : uiText('Standard (fixed)') })));
  mk(g, 'fr_experience', uiText('Experience'), 'select',
     (opts.fr_experience || []).map(v => ({ value: v, label: uiText(v) })));
  mk(g, 'fr_collisions', uiText('Collisions with traffic'), 'bool');

  g = section(uiText('AI'), uiText('leave at 0 for a player-only server. Skill spread stops them clumping'));
  mk(g, 'ai', uiText('AI cars'), 'number');
  mk(g, 'skill_min', uiText('Skill min'), 'number');
  mk(g, 'skill_max', uiText('Skill max'), 'number');

  g = section(uiText('Time & weather'), uiText('time multiplier 0 freezes the clock'));
  mk(g, 'tod_hour', uiText('Time of day (hour)'), 'number');
  mk(g, 'tod_minute', uiText('Minute'), 'number');
  mk(g, 'time_mult', uiText('Time multiplier'), 'number');
  mk(g, 'weather', uiText('Weather'), 'select', opts.weather);
  mk(g, 'weather_behaviour', uiText('Weather behaviour'), 'select', opts.weather_behaviour);
  mk(g, 'grip', uiText('Initial grip'), 'select', opts.grip);
  /* Damage: a switch first, the amount beside it. */
  {
    if (prof.damage_pct == null) prof.damage_pct = 100;
    const l = el('label', 'ctl');
    const box = el('input');
    box.type = 'checkbox';
    box.checked = Number(prof.damage_pct) > 0;
    l.append(box, el('span', null, uiText('Car damage')));
    g.append(l);
    mk(g, 'damage_pct', uiText('Damage amount (%)'), 'number', { min: 1, max: 100 });
    const amount = g.lastChild;
    const inp = amount.querySelector('input');
    const show = () => { amount.style.visibility = box.checked ? '' : 'hidden'; };
    box.onchange = () => {
      prof.damage_pct = box.checked ? 100 : 0;
      if (box.checked) inp.value = 100;
      show();
    };
    show();
  }

  g = section(uiText('Rules'));
  mk(g, 'tuning', uiText('Tuning'), 'select', opts.tuning);
  mk(g, 'pi_min', uiText('PI min (0 = no limit)'), 'number', { step: 0.1 });
  mk(g, 'pi_max', uiText('PI max (0 = no limit)'), 'number', { step: 0.1 });

  g = section(uiText('Access'), uiText('leave blank for an open server'));
  mk(g, 'driver_password', uiText('Driver password'), 'password');
  mk(g, 'spectator_password', uiText('Spectator password'), 'password');
  mk(g, 'admin_password', uiText('Admin password'), 'password');

  // the lists themselves are on the Drivers page (drivers.rs)
  g = section(uiText('Who may join'), uiText('from the next start on; the lists are on the Drivers page'));
  {
    const say = text => { const n = el('div', 'tiny dim', esc(text)); g.lastChild.lastChild.append(n); return n; };
    mk(g, 'allow_only', uiText('Only drivers on the allow list'), 'bool');
    say(DRV_ALLOW());
    const noAdmin = say(DRV_NO_ADMIN());
    mk(g, 'refuse_no_id', uiText('Refuse drivers without a Steam ID'), 'bool');
    say(DRV_NO_ID());
    const web = el('div', 'tiny warn-text', esc(DRV_WEB()));
    web.style.gridColumn = '1/-1';
    g.append(web);
    noAdmin.className = 'tiny warn-text';
    const paint = () => {
      noAdmin.style.display = prof.allow_only && !prof.admin_password ? '' : 'none';
      web.style.display = String(prof.entry_list_url || '').trim() ? '' : 'none';
    };
    c.addEventListener('input', paint);
    c.addEventListener('change', paint);
    paint();
  }

  g = section(uiText('Session pacing'), uiText('both were hardcoded to 10 before'), true);
  mk(g, 'overtime_wait', uiText('Overtime wait, next session (s)'), 'number');
  mk(g, 'max_wait_to_box', uiText('Max wait to box (s)'), 'number');

  g = section(uiText('In-game date'), uiText('the clock starts here; multiplier 0 freezes it'), true);
  mk(g, 'tod_year', uiText('Year'), 'number', { min: 2020, max: 2035 });
  mk(g, 'tod_month', uiText('Month'), 'number');
  mk(g, 'tod_day', uiText('Day'), 'number');
  mk(g, 'tod_second', uiText('Second'), 'number');

  /* Results. ⚠ EVO writes them only for a Ranked listing, and with a folder AND
     an address the message it sends is empty (results.rs). */
  g = section(uiText('Results'), uiText('a file at the end of every session, shown on the Results page'));
  {
    mk(g, 'write_results', uiText('Save results'), 'bool');
    const on = g.lastChild.querySelector('input'), type = c.querySelector('select.session-type');
    const note = el('div', 'tiny warn-text');
    const fix = el('button', 'sm', uiText('List it as Ranked'));
    const paint = () => {
      const want = on.checked || !!String(prof.results_path || '').trim(), post = !!String(prof.results_post_url || '').trim();
      const text = !want ? '' : prof.session_type !== 'RANKED' ? uiText('EVO writes results only for servers listed as Ranked.')
        : post && prof.results_path ? uiText('With a folder and a web address, EVO sends an empty message to the address. Use one of them.')
        : post ? uiText('These results go to the web address, so the Results page cannot show them.') : '';
      note.textContent = text + ' ';
      if (want && prof.session_type !== 'RANKED') note.append(fix);
      note.style.display = text ? '' : 'none';
    };
    fix.onclick = () => { prof.session_type = type.value = 'RANKED'; paint(); };
    type.addEventListener('change', paint);
    g.append(note);
    mk(g, 'results_path', uiText('Results path'), 'text');
    g.lastChild.querySelector('input').placeholder = uiText('empty: a folder of ACECM');
    mk(g, 'results_post_url', uiText('Results POST URL'), 'text');
    g.addEventListener('input', paint);
    g.addEventListener('change', paint);
    paint();
  }

  g = section(uiText('Visibility & output'), uiText('private servers skip the public browser'), true);
  mk(g, 'no_lobby', uiText('Private — do NOT list in the server browser'), 'bool');
  mk(g, 'export_json', uiText('Export season JSON'), 'bool');

  g = section(uiText('Handicaps'), uiText('per car: name:ballast:restrictor, comma separated'), true);
  mk(g, 'car_handicaps', uiText('Car handicaps'), 'text');

  // ⚠ Display only. Which track the server HOSTS is chosen once, above; this
  // just corrects the NAME when a track is sitting in a borrowed stock slot,
  // so maps and labels do not report the host's name.
  g = section(uiText('Slot label'),
    uiText('Only for a borrowed-slot install: what is really in that stock slot. A native install already reports its own name.'), true);
  trackPicker(g, 'track_label', uiText('Really running'),
              (extra && extra.modTracks) || [],
              uiText('Nothing borrowed — report the track as-is'));

  // Picking a mod used to start a whitelist of THAT car only, which banned
  // every Kunos car. Default is: all stock cars stay allowed; tiles add mods.
  if (prof.allow_kunos == null)
    prof.allow_kunos = !((prof.cars || []).length) ||
      (prof.cars || []).every(id => {
        const m = ((extra && extra.cat && extra.cat.cars) || [])
          .find(x => x.id === id);
        return !m || m.mod;
      });
  g = section(uiText('Cars allowed'),
    uiText('Stock and modded are separate switches — one click each.'));
  const cars = ((extra && extra.cat && extra.cat.cars) || []);
  const chosen = new Set(prof.cars || []);
  const box = el('div');
  box.style.cssText = 'grid-column:1/-1';
  const policy = el('div', 'row wrap');
  policy.style.marginBottom = '8px';
  const chips = el('div', 'row wrap');
  // Two INDEPENDENT axes. The old three buttons could not express "all
  // Kunos, no mods": picking "all Kunos + the mods I pick" with nothing
  // picked fell straight back to every installed mod, so the only way to run
  // a stock-only server was to whitelist ~100 Kunos cars by hand.
  if (prof.mods == null || prof.mods === '') {
    const pickedMods = (prof.cars || []).filter(id => {
      const m = cars.find(x => x.id === id);
      return m ? m.mod : true;
    });
    prof.mods = pickedMods.length ? 'pick'
              : (prof.allow_kunos === false ? 'none' : 'all');
  }
  const setStock = (on) => {
    prof.allow_kunos = !!on;
    if (!on && prof.mods === 'none') prof.mods = 'pick';
    prof.cars = [...chosen];
    redraw();
  };
  const setMods = (mode) => {
    prof.mods = mode;
    if (mode !== 'pick') {
      // drop mod picks so the tiles do not contradict the switch
      [...chosen].forEach(id => {
        const m = cars.find(x => x.id === id);
        if (!m || m.mod) chosen.delete(id);
      });
    }
    if (mode === 'none' && prof.allow_kunos === false && !chosen.size)
      prof.allow_kunos = true;
    prof.cars = [...chosen];
    redraw();
  };
  const redraw = () => {
    policy.innerHTML = '';
    const stockRow = el('div', 'row wrap');
    stockRow.append(el('span', 'tiny dim', uiText('Stock cars')));
    const stockSeg = el('div', 'seg');
    [[true, uiText('All Kunos')], [false, uiText('Only the ones I pick')]].forEach(([v, lab]) => {
      const b = el('button',
        'sm' + ((!!prof.allow_kunos === v) ? ' primary' : ''), lab);
      b.onclick = () => setStock(v);
      stockSeg.append(b);
    });
    stockRow.append(stockSeg);
    const modRow = el('div', 'row wrap');
    modRow.style.marginTop = '6px';
    modRow.append(el('span', 'tiny dim', uiText('Modded cars')));
    const modSeg = el('div', 'seg');
    [['all', uiText('All mods')], ['none', uiText('No mods')],
     ['pick', uiText('Only the ones I pick')]].forEach(([k, lab]) => {
      const b = el('button', 'sm' + (prof.mods === k ? ' primary' : ''), lab);
      b.onclick = () => setMods(k);
      modSeg.append(b);
    });
    modRow.append(modSeg);
    policy.append(stockRow, modRow);
    chips.innerHTML = '';
    const note =
      prof.mods === 'all'
        ? (prof.allow_kunos ? uiText('Every stock car and every installed mod is allowed.')
                            : uiText('Every installed mod is allowed. No stock cars.'))
      : prof.mods === 'none'
        ? (prof.allow_kunos ? uiText('Stock cars only. Mods cannot join.')
                            : uiText('Only the stock cars you highlight below can join.'))
        : uiText('Click mods below to allow them')
          + (prof.allow_kunos ? uiText('. Stock cars stay allowed.') : uiText(' (stock cars off).'));
    chips.append(el('span', 'tiny dim', note));
    if (prof.mods === 'pick' || !prof.allow_kunos) {
      [...chosen].forEach(id => {
        const meta = cars.find(x => x.id === id);
        const b = el('button', 'sm',
          `${esc(meta ? meta.label : id)} ✕`);
        b.title = id;
        b.onclick = () => { chosen.delete(id); prof.cars = [...chosen]; redraw(); };
        chips.append(b);
      });
    }
    paints.forEach(fn => fn());
  };
  /* Pick cars by looking at them.

     ⚠ A <select> cannot show a picture, and an id like preset_695b_mech_1
     tells you nothing about which car it is. These are the same Vulkan renders
     the gallery uses, keyed by MODEL - the catalogue is keyed by preset, and
     several presets share one model, so the thumbnail comes from x.model.

     Modded and Kunos are deliberately separate lists: mods are the ones you
     choose on purpose, and 11 of them were previously lost among 97. */
  const paints = [];
  const panels = el('div');
  panels.style.cssText = 'grid-column:1/-1';
  const panel = (title, list, open) => {
    if (!list.length) return;
    const d = el('details');
    if (open) d.open = true;
    d.style.margin = '4px 0';
    d.append(el('summary', 'tiny dim', `${title} — ${list.length}`));
    const wrap = el('div');
    wrap.style.cssText = 'display:grid;gap:6px;margin:8px 0 4px;'
      + 'grid-template-columns:repeat(auto-fill,minmax(104px,1fr));'
      + 'max-height:260px;overflow:auto';
    list.forEach(x => {
      const t = el('div');
      const on = () => chosen.has(x.id);
      const paint = () => {
        t.style.cssText = 'cursor:pointer;border-radius:6px;overflow:hidden;'
          + 'border:1px solid ' + (on() ? 'var(--accent)' : 'var(--line,#262b31)')
          + ';background:var(--card,#16191d)';
      };
      const img = el('img');
      img.loading = 'lazy';
      img.alt = '';   // blank, not a broken-image glyph + caption
      img.style.cssText = 'width:100%;display:block;aspect-ratio:3/2;'
        + 'object-fit:cover;background:#0c0e11';
      img.src = 'api/thumb/car?small=1&id=' + encodeURIComponent(x.model || x.id)
              + '&preset=' + encodeURIComponent(x.id) + picV();
      // a car with no render yet (server-only mods have no client package)
      // shows a blank tile rather than a broken image
      img.onerror = () => { img.style.visibility = 'hidden'; };
      const cap = el('div', 'tiny');
      cap.style.cssText = 'padding:4px 6px;line-height:1.25';
      cap.textContent = x.label;
      // ⚠ No model means no geometry on THIS machine - the car is named in
      // cars.json but its package is not installed, so there is nothing to
      // render. Say so, or the blank tile reads as a broken thumbnail.
      if (!x.model) {
        const w = el('div', 'tiny dim');
        w.textContent = uiText('not installed here');
        cap.append(w);
      }
      t.append(img, cap);
      t.title = x.model ? x.id : x.id + uiText(' — no content installed for this car');
      t.onclick = () => {
        // Clicking a tile is a PICK, so flip that axis into pick mode rather
        // than silently wiping the other one.
        if (x.mod && prof.mods !== 'pick') { prof.mods = 'pick'; chosen.clear(); }
        if (!x.mod && prof.allow_kunos) { prof.allow_kunos = false; chosen.clear(); }
        if (on()) chosen.delete(x.id); else chosen.add(x.id);
        prof.cars = [...chosen];
        redraw();
      };
      paints.push(paint);
      paint();
      wrap.append(t);
    });
    d.append(wrap);
    panels.append(d);
  };
  panel(uiText('Modded cars'), cars.filter(x => x.mod), true);
  panel(uiText('Kunos cars'), cars.filter(x => !x.mod), false);

  // ⚠ `policy` was BUILT and repainted but never put in the DOM, so the
  // whole car-policy control has been invisible: the only way to change
  // what a server allows was clicking the car tiles one at a time.
  box.append(policy, chips, panels);
  g.append(box);
  redraw();

  g = section(uiText('Penalties'),
    uiText('Per server — carried in this server’s season blob, so no game files are modified. Accepted by the server, but enforcement is unverified: test it by cutting a corner on track.'));
  mk(g, 'penalties', uiText('Enable custom penalties'), 'bool');
  mk(g, 'car_cut_tyres_out', uiText('Wheels off track to count as a cut (1-4)'), 'number');
  mk(g, 'warning_trigger_countdown', uiText('Warnings before the penalty'), 'number');
  mk(g, 'time_penalty_ms', uiText('Time penalty (ms)'), 'number');

  g = section(uiText('Ports & files'), uiText('internal ports default to the listener port'));
  mk(g, 'tcp_port', uiText('TCP/UDP port'), 'number');
  mk(g, 'http_port', uiText('HTTP status port'), 'number');
  mk(g, 'tcp_internal_port', uiText('TCP internal (0 = same)'), 'number');
  mk(g, 'udp_internal_port', uiText('UDP internal (0 = same)'), 'number');
  mk(g, 'entry_list_path', uiText('Entry list path'), 'text');
  mk(g, 'entry_list_url', uiText('Entry list URL'), 'text');
  mk(g, 'log', uiText('Log file'), 'text');

  /* ---- what this server pulls in ---------------------------------------
     Shown where the track and cars are chosen, because that is where the
     consequence belongs: pick modded content and it is shared for joiners and
     copied to the server automatically. The only thing worth a button is the
     one job that is slow and deliberate - putting a track into the server's
     own package. */
  const need = el('div', 'card');
  need.innerHTML = '<h2>' + uiText('Content this server needs') + '</h2>';
  need.append(el('div', 'tiny dim',
    uiText('Modded track and cars are shared for joiners automatically, and car mods are copied to the server when it starts. Stock content is never shared — everyone already has it.')));
  const needBody = el('div');
  needBody.style.marginTop = '8px';
  need.append(needBody);
  (async () => {
    const info = await api('share/auto');
    const me = ((info && info.servers) || []).find(x => x.id === prof.id);
    needBody.innerHTML = '';
    if (!me) {
      needBody.append(el('div', 'tiny dim',
        uiText('Save the server once and this will fill in.')));
      return;
    }
    const n = me.needs || {}, gaps = me.gaps || {};
    const bits = [...(n.tracks || []), ...(n.mods || [])];
    needBody.append(el('div', 'tiny dim', bits.length
      ? uiText('Modded content: {0}', bits.map(esc).join(', '))
      : uiText('Nothing modded — this server needs no downloads.')));
    if ((gaps.mods || []).length) {
      needBody.append(el('div', 'warn',
        '<b>' + uiText('Not on the server yet:') + '</b> ' + (gaps.mods || []).map(esc).join(', ')
        + '<br>' + uiText('These are copied over automatically when you start it.')));
    }
    if (gaps.track) {
      // ⚠ No button. The user asked for this to be automatic, and a button
      // that deploys is a button that can be forgotten - which is exactly how
      // a server ends up advertising a track it cannot host. Starting the
      // server puts it into the package.
      const box = el('div', 'warn');
      box.innerHTML = '<b>' + uiText('{0} is not in the server content package yet.', esc(gaps.track))
        + '</b><br>' + uiText('It is added automatically when you start this server. That rewrites the package index, so the first start after adding a track takes longer than usual.');
      needBody.append(box);
    }
  })();
  // ⚠ into the editor card, NOT a page-level `p` - there is no such variable
  // in this function, and referencing it threw before anything was appended,
  // so the whole Servers page rendered blank after opening an editor.
  c.append(need);

  const row = el('div', 'row');
  const save = el('button', 'primary', uiText('Save'));
  save.onclick = async () => {
    const r = await api('profiles/save', prof);
    if (!r || r.ok === false || r.error) return; // not saved: api() showed why
    editing = null; toast(uiText('Saved')); serversPage();
  };
  const cancel = el('button', null, uiText('Cancel'));
  cancel.onclick = () => { editing = null; serversPage(); };
  row.append(save, cancel);
  c.append(row);
  return c;
}
