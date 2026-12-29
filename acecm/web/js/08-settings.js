/* ACECM UI - settings. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* ------------------------------------------------------------- settings -- */
// Keep the keys in config.json, and make them available in tooltips.
const settingLabels = {
  ui_theme: 'Theme',
  pit_btn_kind: 'Pit button type',
  pit_btn_id: 'Pit button device ID',
  pit_btn_mask: 'Pit button mask',
  pit_btn_label: 'Pit button name',
  pit_key: 'Pit shortcut',
  server_dir: 'Server folder',
  server_exe: 'Server executable',
  tools_dir: 'Tools folder',
  game_exe: 'Game executable',
  game_dir: 'Game folder',
  ace_dir: 'Game saves folder',
  mods_dir: 'Server mods folder',
  client_mods_dir: 'Client mods folder',
  steam_appid: 'Steam app ID',
  update_repo: 'Update repository',
  update_url: 'Update URL',
  update_token: 'Update token',
  ui_port: 'Interface port',
  listen: 'Listen address',
  telemetry_port: 'Telemetry port',
  backend_port: 'Lobby proxy port',
  convert: 'Conversion settings',
  evoview: 'evoview settings',
  backend_listen: 'Lobby proxy listen address',
  default_tcp_port: 'Default TCP port',
  default_http_port: 'Default HTTP port',
  ace_server_dir: 'Server saves folder',
  client_mods: 'Client mods folder',
  server_mods: 'Server mods folder',
};
function settingLabel(key) {
  return Object.hasOwn(settingLabels, key) ? uiText(settingLabels[key]) : key;
}

async function settingsPage() {
  const cfg = await api('config');
  const p = $('#page');
  p.innerHTML = '';
  // config.json did not parse: say so, rather than let saves fail one by one
  if (cfg && cfg.config_error) {
    const bad = el('div', 'card');
    bad.style.borderLeft = '3px solid var(--red)';
    bad.append(el('h2', null, uiText('Settings file problem')), el('div', 'tiny', esc(cfg.config_error)));
    p.append(bad);
  }

  const language = el('div', 'card');
  const picker = el('select');
  picker.id = 'ui-language';
  for (const [code, name] of Object.entries(uiLanguages)) picker.add(new Option(name, code));
  picker.value = document.documentElement.lang;
  const label = el('label', 'f');
  label.append(el('span', null, uiText('Language')), picker);
  const note = el('div', 'tiny dim', uiText('Some messages from the game or server may appear in English.'));
  language.append(label, note);
  p.append(language);
  picker.onchange = async () => {
    const previous = document.documentElement.lang;
    // (ask, not confirm: the app's window answers confirm() with no, unseen)
    if (!await ask(uiText('Reload ACECM to change language? Unsaved edits will be lost.'))) {
      picker.value = previous;
      return;
    }
    picker.disabled = true;
    const result = await api('config', { ui_language: picker.value });
    if (result && !result.error && result.ui_language === picker.value) {
      location.reload();
      return;
    }
    picker.value = previous;
    picker.disabled = false;
    note.textContent = uiText('Could not save language.');
  };

  /* ---- disk space ------------------------------------------------------
     EVO content is enormous - about 600 MB a car, several GB a track - so a
     modest collection runs to tens of gigabytes. Windows can store it
     compressed and decompress on read, which the game never notices.
     Measured on a real folder: 46.3 GB held in 11.6 GB, 4.0 to 1.

     ⚠ The readout has to be LOGICAL vs ON-DISK. A file's size does not
     change when it is compressed, so printing file sizes would show the same
     number before and after and look broken - the whole point is the gap
     between what the content weighs and what it occupies. */
  const diskCard = el('div', 'card');
  diskCard.innerHTML = '<h2>' + uiText('Disk space') + '</h2>';
  const diskLine = el('div', 'tiny dim', uiText('Measuring the mods folder…'));
  diskCard.append(diskLine);
  const diskRow = el('div', 'row');
  diskCard.append(diskRow);
  p.append(diskCard);

  const fmtDiskGB = b => (Number(b || 0) / 1e9).toFixed(2) + ' GB';
  const paintDisk = (m) => {
    diskRow.innerHTML = '';
    if (!m || !m.ok) {
      /* ⚠ "measuring" is not a failure: the walk takes longer than the
         browser waits, so it runs in the background and we poll. Saying
         "could not measure" here made a working feature look broken. */
      if (m && m.measuring) {
        diskLine.textContent = uiText('Measuring the mods folder…');
        // (not after you have left the page)
        setTimeout(() => { if (diskLine.isConnected) api('compress').then(paintDisk).catch(() => {}); }, 3000);
        return;
      }
      diskLine.textContent = (m && m.supported === false)
        ? uiText('Disk compression is a Windows feature — not available here.')
        : ((m && m.error) || uiText('could not measure the mods folder'));
      return;
    }
    const pct = m.logical ? Math.round((1 - m.on_disk / m.logical) * 100) : 0;
    diskLine.innerHTML = uiText('{0} of mods stored in {1} on disk',
      '<b>' + fmtDiskGB(m.logical) + '</b>', '<b>' + fmtDiskGB(m.on_disk) + '</b>')
      + (m.ratio >= 1.05
          ? uiText(' — {0} to 1, saving {1} ({2}%)', m.ratio.toFixed(1), fmtDiskGB(m.saved), pct)
          : uiText(' — not compressed yet'))
      + '<br><span class="dim">' + esc(m.path) + ' · '
      + uiText('{0} files', Number(m.files).toLocaleString()) + '</span>';
    const go = el('button', 'primary',
                  m.ratio >= 1.05 ? uiText('Compress again') : uiText('Compress mods folder'));
    go.title = uiText('Windows stores the files compressed and decompresses them on read. The game sees ordinary files.');
    go.onclick = async () => {
      if (!await ask(uiText('Compress the mods folder?\n\n{0} across {1} files. This takes a while, and the game should be closed.\n\nNothing about the content changes - only how much disk it uses, and it can be undone.', fmtDiskGB(m.logical), Number(m.files).toLocaleString()))) return;
      const r = await api('compress/start', {});
      if (!r.ok) { toast(r.error || uiText('could not start'), true); return; }
      watchCompress();
    };
    diskRow.append(go);
    if (m.ratio >= 1.05) {
      const un = el('button', 'sm', uiText('Undo'));
      un.title = uiText('Store the files uncompressed again');
      un.onclick = async () => {
        if (!await ask(uiText('Store the mods folder uncompressed again?\n\nThat needs about {0} of free space.', fmtDiskGB(m.logical)))) return;
        const r = await api('compress/start', { undo: true });
        if (!r.ok) { toast(r.error || uiText('could not start'), true); return; }
        watchCompress();
      };
      diskRow.append(un);
    }
  };
  const watchCompress = () => {
    diskRow.innerHTML = '';
    diskLine.textContent = uiText('Working… this can take a while on a large folder. You can leave this page.');
    // from the live feed; page-scoped, and a revisit picks it up again below
    let sawActive = false, ended = false;
    const off = livePage('compress', s => {
      if (ended) return;
      const st = s.compress || {};
      if (st.active) { sawActive = true; return; }
      // ⚠ a snapshot from just BEFORE Start shows the last run's result
      if (!sawActive) return;
      ended = true;
      setTimeout(() => off(), 0);
      if (st.phase === 'error') {
        toast(st.error || uiText('compression failed'), true);
        api('compress?refresh=1').then(paintDisk);
        return;
      }
      if (st.phase === 'done') {
        const b = st.before || {}, a = st.after || {};
        toast(uiText('Mods folder: {0} → {1} ({2} freed)', fmtDiskGB(b.on_disk),
          fmtDiskGB(a.on_disk), fmtDiskGB(Math.max(0, (b.on_disk || 0) - (a.on_disk || 0)))));
        paintDisk(a);
        return;
      }
    });
    liveKick();
  };
  /* measured lazily: walking ~90k files costs seconds and must not hold up
     the rest of Settings */
  api('compress').then(paintDisk).catch(() => {});
  api('compress/status').then(st => {
    if (st && st.ok && st.active) watchCompress();
  }).catch(() => {});

  /* ---- launch the game, on its own -------------------------------------
     ⚠ Deliberately NOT on Drive. Drive writes a session and then launches;
     this just starts the game with nothing set up, which is only useful for
     poking at menus and reading what the game writes back. Putting it on the
     page you use every day is how it gets pressed by accident, so it lives
     at the top of Settings - somewhere you have to mean to go - and asks
     before it does anything. */
  const lc = el('div', 'card');
  lc.innerHTML = '<h2>' + uiText('Launch the game') + '</h2>';
  lc.append(el('div', 'tiny dim',
    uiText('Starts Assetto Corsa EVO on its own, with no session written - for checking what the game does to its own files. To actually drive, use Drive: it writes the session first.')));
  const lrow = el('div', 'row');
  const lbtn = el('button', 'sm', uiText('Launch game'));
  const lnote = el('span', 'tiny dim');
  lbtn.onclick = async () => {
    if (!await ask(uiText('Launch Assetto Corsa EVO now? No session is written - the game starts with whatever it last had.'))) return;
    lbtn.disabled = true;
    lnote.textContent = uiText('launching…');
    try {
      opti.disabled = true;
      const r = await apiLong('game/launch', {}, 120000);
      lnote.textContent = r && r.ok
        ? uiText('launched') + (r.via ? ' (' + r.via + ')' : '')
        : ((r && r.error) || uiText('could not launch'));
      if (!r || !r.ok) toast((r && r.error) || uiText('Could not launch'), true);
    } finally {
      opti.disabled = lbtn.disabled = false;
    }
  };
  lrow.append(lbtn, lnote);
  const optiLabel = el('label', 'ctl');
  const opti = el('input');
  opti.type = 'checkbox';
  opti.id = 'use-optiscaler';
  opti.checked = cfg.optiscaler === true;
  optiLabel.append(opti, document.createTextNode(' ' + uiText('I use OptiScaler')));
  const optiHint = el('div', 'tiny dim', uiText('Starts EVO through Steam and skips the intro. Drive then goes through the game menu, so the track comes up a little later. Your OptiScaler files are not touched.'));
  const optiTip = el('div', 'tiny', uiText('OptiScaler is in your game folder. If the game closes while it starts, turn this on.'));
  optiTip.hidden = !cfg.optiscaler_found || opti.checked;
  optiTip.style.marginBottom = '10px';
  optiHint.style.marginBottom = '10px';
  // (beside the hint, not in it: a long hint is folded to two lines)
  lc.append(optiLabel, optiHint, optiTip, lrow);
  p.append(lc);

  // (The "More" card that linked Game settings, Backend and Logs is gone:
  // Game settings is a tab beside this page, the other two are Diagnostics.)


  // ---- faster start ------------------------------------------------------
  const boot = el('div', 'card');
  boot.innerHTML = '<h2>' + uiText('Starting and switching') + '</h2>' + '<div class="tiny dim" style="margin-bottom:10px">' + uiText('Small changes to the game\'s program file. ACECM keeps a copy of it and puts them back after a game update. Close the game before you switch the first three.') + '</div>';
  const mods = [
    ['fast', uiText('Start the game faster'),
      uiText('The game reads your mods once and keeps its finished shaders, and does not wait for its files one by one. With 47 car mods Drive is on the track after about 22 seconds.')],
    ['skip', uiText('Drive goes straight to the track'),
      uiText('Drive starts or joins from the loading screen; the menu opens when you leave. It also no longer goes away after 40 seconds without input.')],
    ['live', uiText('Add new cars and tracks while the game runs'),
      uiText('What you convert, build or install goes into the open game once you are in the garage. A car that is already in it needs a restart to change. Free roam alone on your own maps needs this too.')],
  ];
  const mboxes = {};
  for (const [id, name, about] of mods) {
    const lab = el('label', 'ctl');
    const box = el('input');
    box.type = 'checkbox';
    box.disabled = true;
    const note = el('div', 'tiny dim', about);
    note.style.margin = '2px 0 10px';
    mboxes[id] = { box, note };
    box.onchange = async () => {
      const on = box.checked;
      box.disabled = true;
      const r = await apiLong('startmods', { mod: id, on }, 60000);
      box.disabled = false;
      if (!r || !r.ok) {
        box.checked = !on;
        toast((r && r.error) || uiText('could not change the game'), true);
        return;
      }
      toast(on ? uiText('{0}: on', name) : uiText('{0}: off', name));
    };
    lab.append(box, document.createTextNode(' ' + name));
    boot.append(lab, note);
  }
  api('startmods').then(r => {
    for (const id in mboxes) {
      const m = mboxes[id];
      const st = (r && r[id]) || { error: (r && r.error) || uiText('no answer') };
      m.box.checked = !!st.applied;
      m.box.disabled = !st.available;
      if (!st.available) {
        m.note.textContent = uiText('Not possible with this version of the game: {0}.', st.error || uiText('unknown'));
      }
    }
  });

  // (no change to the game's file, so it works without the three above)
  const klab = el('label', 'ctl');
  const kbox = el('input');
  kbox.type = 'checkbox';
  kbox.checked = cfg.keep_game !== false;
  kbox.onchange = async () => {
    const r = await api('config', { keep_game: kbox.checked });
    if (r && r.error) { toast(r.error, true); kbox.checked = !kbox.checked; return; }
    toast(kbox.checked ? uiText('Drive keeps the game open') : uiText('Drive starts the game anew'));
  };
  const knote = el('div', 'tiny dim', uiText('Drive changes car, track or server in the open game, in a few seconds. It starts the game anew when that does not work, or when your mods have changed.'));
  knote.style.margin = '2px 0 10px';
  klab.append(kbox, document.createTextNode(uiText(' Keep the game open between drives')));
  boot.append(klab, knote);

  const dlab = el('label', 'ctl');
  const dbox = el('input');
  dbox.type = 'checkbox';
  dbox.checked = cfg.direct_start !== false;
  dbox.onchange = async () => {
    const r = await api('config', { direct_start: dbox.checked });
    if (r && r.error) { toast(r.error, true); dbox.checked = !dbox.checked; return; }
    toast(dbox.checked ? uiText('Known sessions start past the garage') : uiText('Drive always loads the garage first'));
  };
  const dhint = el('div', 'tiny dim', uiText('Single player you have driven before starts without loading the garage first, about 13 seconds sooner. In practice a known car and a known track are enough. A race has the opponents of the last time.'));
  dhint.style.margin = '2px 0 10px';
  dlab.append(dbox, document.createTextNode(uiText(' Straight onto the track when it is known')));
  boot.append(dlab, dhint);
  dbox.disabled = opti.checked;
  opti.onchange = async () => {
    const on = opti.checked;
    opti.disabled = lbtn.disabled = dbox.disabled = true;
    const r = await api('config', { optiscaler: on });
    if (!r || r.error || r.optiscaler !== on) {
      opti.checked = !on;
      toast((r && r.error) || uiText('Could not save the OptiScaler setting.'), true);
    }
    dbox.disabled = opti.checked;
    optiTip.hidden = !cfg.optiscaler_found || opti.checked;
    opti.disabled = lbtn.disabled = false;
  };

  // ---- in-game HUD -------------------------------------------------------
  const hud = el('div', 'card');
  hud.innerHTML = '<h2>' + uiText('In-game HUD') + '</h2><div class="tiny dim" style="margin-bottom:10px">' + uiText('EVO has no units setting — the speedometer is hard-wired to km/h. This redraws it in mph while the game is running, and looks the same otherwise. Nothing on disk changes, so launching straight from Steam is unaffected.') + '</div>';
  const hrow = el('div', 'row wrap');
  const hlab = el('label', 'ctl');
  const hbox = el('input');
  hbox.type = 'checkbox';
  hbox.checked = !!cfg.hud_mph;
  hbox.onchange = async () => {
    const r = await api('config', { hud_mph: hbox.checked });
    if (r && r.error) { toast(r.error, true); hbox.checked = !hbox.checked; return; }
    // apply straight away if a session is up, rather than at the next poll
    const now = await api('hud/mph', { on: hbox.checked });
    toast(now && now.ok
      ? (hbox.checked ? uiText('Speedometer set to mph') : uiText('Speedometer back to km/h'))
      : (hbox.checked ? uiText('Saved — applies when the HUD is up') : uiText('Saved')));
  };
  hlab.append(hbox, document.createTextNode(uiText(' Speedometer in mph')));
  hrow.append(hlab);
  hud.append(hrow);

  // ---- back to pits on a button -----------------------------------------
  hud.append(el('h2', null, uiText('Back to pits')));
  hud.append(el('div', 'tiny dim',
    uiText('Sends the car to the pitlane immediately, even at speed. The game can already do this — its own button just lives in the pause menu and is hidden while you are on track. Bind a wheel, button box or controller button to reach it without pausing.')));
  const prow = el('div', 'row wrap');
  prow.style.marginTop = '8px';
  const bound = el('span', 'pill ' + (cfg.pit_btn_mask ? 'on' : 'off'));
  bound.innerHTML = '<i class="dot"></i>'
    + esc(cfg.pit_btn_label || uiText('not bound'));
  const bind = el('button', 'sm primary', uiText('Bind a button'));
  bind.onclick = async () => {
    const was = bind.textContent;
    bind.disabled = true;
    bind.textContent = uiText('Press it now…');
    const r = await apiLong('pit/capture', { seconds: 6 }, 20000);
    bind.disabled = false;
    bind.textContent = was;
    if (!r || !r.ok) { toast((r && r.error) || uiText('nothing pressed'), true); return; }
    const s = await api('pit/bind',
      { kind: r.kind, id: r.id, mask: r.mask, label: r.label });
    if (s && s.error) { toast(s.error, true); return; }
    toast(uiText('Bound to {0}', r.label));
    settingsPage();
  };
  const clear = el('button', 'sm', uiText('Clear'));
  clear.onclick = async () => {
    await api('pit/bind', { kind: '', id: '', mask: 0, label: '' });
    toast(uiText('Binding cleared'));
    settingsPage();
  };
  const test = el('button', 'sm', uiText('Test now'));
  test.title = uiText('Send the car to the pits right now');
  test.onclick = async () => {
    const r = await api('pit/go', {});
    toast(r && r.ok ? uiText('Sent to pits')
                    : ((r && r.error) || uiText('not in a session')), !(r && r.ok));
  };
  prow.append(bound, bind, clear, test);
  hud.append(prow);

  const krow = el('div', 'row wrap');
  krow.style.marginTop = '8px';
  const kin = el('input');
  kin.value = cfg.pit_key || '';
  kin.placeholder = 'ctrl+y';
  kin.style.maxWidth = '10em';
  const ksave = el('button', 'sm', uiText('Save key'));
  ksave.onclick = async () => {
    const r = await api('config', { pit_key: kin.value.trim() });
    toast(r && r.error ? r.error
          : (kin.value.trim() ? uiText('Keyboard shortcut set') : uiText('Keyboard shortcut off')),
          !!(r && r.error));
  };
  krow.append(el('span', 'tiny dim', uiText('Keyboard ')), kin, ksave);
  hud.append(krow);
  hud.append(el('div', 'tiny dim',
    uiText('The keyboard shortcut only fires while the game is the window in front, so it cannot go off while you are typing elsewhere. A bound wheel/controller button works whatever has focus. Leave the key box empty to turn the shortcut off.')));
  hud.append(el('div', 'tiny dim',
    uiText('Verified in single-player. In multiplayer the server decides whether to honour it, so it may simply do nothing.')));
  p.append(boot);
  p.append(hud);

  // Install to a permanent folder + Start Menu shortcut, so the exe never has
  // to be hunted down again.
  const ins = await api('install');
  const ic = el('div', 'card');
  ic.innerHTML = '<h2>' + uiText('Install') + '</h2>';
  if (!ins.frozen) {
    ic.append(el('div', 'tiny dim', esc(ins.note || '')));
  } else if (ins.running_installed) {
    ic.append(el('div', 'tiny dim',
      uiText('Running the installed copy — {0}', '<code>' + esc(ins.installed_exe) + '</code>')));
  } else {
    ic.append(el('div', 'tiny dim',
      uiText('Running from {0}. Install puts a copy in {1} with a Start Menu shortcut. Your profiles and settings are not touched.', '<code>' + esc(ins.running_exe || '?') + '</code>', '<code>' + esc(ins.install_dir) + '</code>')));
  }
  const irow = el('div', 'row wrap');
  if (ins.frozen) {
    const go = el('button', 'primary sm',
      ins.installed ? uiText('Reinstall / repair shortcuts') : uiText('Install + make shortcut'));
    go.onclick = async () => {
      const r = await api('install/run', { desktop: true });
      toast(r.ok ? uiText('Installed to {0}', r.exe) : (r.error || uiText('Install failed')),
            !r.ok);
      settingsPage();
    };
    irow.append(go);
    if (ins.installed) {
      const rm = el('button', 'sm danger', uiText('Remove shortcuts'));
      rm.onclick = async () => {
        if (!await ask(uiText('Remove the Start Menu and Desktop shortcuts?\n\nYour profiles and settings are kept.'))) return;
        const r = await api('install/remove', {});
        toast(r.ok ? uiText('Shortcuts removed') : (r.error || uiText('Failed')), !r.ok);
        settingsPage();
      };
      irow.append(rm);
    }
  }
  irow.append(el('span', 'pill ' + (ins.start_menu ? 'on' : 'off'),
    '<i class="dot"></i>' + uiText('Start Menu')));
  irow.append(el('span', 'pill ' + (ins.desktop ? 'on' : 'off'),
    '<i class="dot"></i>' + uiText('Desktop')));
  ic.append(irow);
  p.append(ic);

  const pc = el('div', 'card');
  pc.innerHTML = '<h2>' + uiText('Lobby proxy and ports') + '</h2><div class="tiny dim" style="margin-bottom:8px">' + uiText('The game talks to Kunos through this process. Drive\'s public server list and Join need it.') + '</div>';
  const pl = el('label', 'ctl');
  const pbox = el('input');
  pbox.type = 'checkbox';
  pbox.checked = cfg.auto_proxy !== false;
  pbox.onchange = async () => {
    const on = pbox.checked;
    await api('config', { auto_proxy: on });
    if (on) {
      const r = await api('backend/start', { mode: 'proxy' });
      toast(r.ok
        ? uiText('Proxy will start with ACECM and stop when you close the window')
        : (r.error || uiText('Saved, but the proxy did not start')), !r.ok);
    } else {
      toast(uiText('Proxy is manual — it will not start or stop with ACECM'));
    }
  };
  pl.append(pbox, el('span', null,
    uiText('Start the lobby proxy when ACECM opens, and stop it when ACECM closes')));
  pc.append(pl);
  // servers this PC hosts (game and evoview) open their ports on the router
  const ul = el('label', 'ctl');
  const ubox = el('input');
  ubox.type = 'checkbox';
  ubox.checked = cfg.upnp !== false;
  ubox.onchange = async () => {
    await api('config', { upnp: ubox.checked });
    toast(ubox.checked ? uiText('Servers will open their ports on your router (UPnP)')
                       : uiText('UPnP off: forward server ports on your router yourself'));
  };
  ul.append(ubox, el('span', null,
    uiText('Open server ports on my router automatically (UPnP), so players outside my network can join')));
  pc.append(ul);
  p.append(pc);

  const c = el('div', 'card');
  c.innerHTML = '<h2>' + uiText('Paths &amp; ports') + '</h2>';
  const g = el('div', 'grid g2');
  const draft = {};
  Object.entries(cfg).forEach(([k, v]) => {
    if (k === 'ui_language' || k === 'auto_proxy' || k === 'update_token_set' || typeof v === 'boolean') return;
    const l = el('label', 'f', `<span title="${esc(k)}">${esc(settingLabel(k))}</span>`);
    const i = el('input');
    if (k === 'update_token' && cfg.update_token_set) {
      i.placeholder = uiText('(token saved — leave blank to keep it)');
    }
    i.value = v;
    i.oninput = () => { draft[k] = typeof v === 'number' ? Number(i.value) : i.value; };
    l.append(i);
    g.append(l);
  });
  c.append(g);
  const save = el('button', 'primary', uiText('Save settings'));
  save.onclick = async () => {
    const r = await api('config', draft);
    if (r && r.error) return; // api() already showed why
    toast(uiText('Saved — restart ACECM to apply ports'));
  };

  // ---- detected locations -----------------------------------------------
  const dc = el('div', 'card');
  dc.innerHTML = '<h2>' + uiText('Detected locations') + '</h2>' + '<div class="tiny dim">' + uiText('Found from Steam&rsquo;s own library list and Windows known folders, so extra drives and a relocated &ldquo;Saved Games&rdquo; are handled. Leave the matching setting above blank to use detection; anything you type there wins.') + '</div>';
  const drow = el('div', 'row wrap');
  drow.style.margin = '10px 0';
  const redo = el('button', 'sm primary', uiText('Re-detect'));
  const dnote = el('span', 'tiny dim');
  drow.append(redo, dnote);
  const dlist = el('div');
  dc.append(drow, dlist);
  p.append(dc);

  async function showPaths(refresh) {
    dnote.textContent = refresh ? uiText('scanning…') : '';
    const r = await api('detect' + (refresh ? '?refresh=1' : ''));
    dnote.textContent = uiText('{0} ms · steam: {1} · {2} library', r.took_ms, r.steam || uiText('not found'), (r.libraries || []).length);
    if ((r.libraries || []).length !== 1)
      dnote.textContent = uiText('{0} ms · steam: {1} · {2} libraries', r.took_ms, r.steam || uiText('not found'), (r.libraries || []).length);
    dlist.innerHTML = '';
    Object.entries(r.paths || {}).forEach(([k, v]) => {
      dlist.append(el('div', 'chk',
        `<span class="name" title="${esc(k)}">${esc(settingLabel(k))}`
        + `<div class="tiny dim">${esc(v.path || uiText('not found'))}</div></span>`
        + `<span class="pill ${v.exists ? 'on' : (v.pending ? '' : 'off')}">`
        + `<i class="dot"></i>${v.exists ? v.source
             : (v.pending ? uiText('created on first use') : uiText('missing'))}</span>`));
    });
  }
  redo.onclick = () => showPaths(true);
  showPaths(false);

  c.append(save);
  p.append(c);
}
