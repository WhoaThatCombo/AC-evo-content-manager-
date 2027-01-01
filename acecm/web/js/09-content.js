/* ACECM UI - content. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* -------------------------------------------------------------- content -- */
/* Tracks this machine can hand to a joining player.

   ⚠ There was no way to DO this from the UI. Publishing only ever happened as
   a side effect of deploying a track, yet the dashboard tells you to "publish
   from Content" - so the one instruction the app gives had no matching button.
   Sharing is also the thing that makes a modded server joinable at all, which
   makes it too important to be a side effect. */
async function shareCard(p) {
  // ⚠ refresh: content changes often (imports, updates, deletions) and a
  // cached map shows tracks that are gone or misses ones just added.
  const loc = await api('browser/local?refresh=1');
  const reg = await api('registry');
  const shared = {};
  (reg.servers || []).forEach(e => (e.required_tracks || []).forEach(
    t => { shared[t] = e; }));

  const imported = new Set(loc.tracks || []);
  const rows = Object.entries(loc.track_map || {})
    .filter(([, folder]) => imported.has(folder))
    .sort((a, b) => a[0].localeCompare(b[0]));

  const share = await api('share');
  // which servers pull in which track, so each row can say WHY it is shared
  const autoInfo = await api('share/auto');
  const autoWho = {};
  ((autoInfo && autoInfo.servers) || []).forEach(sv => {
    ((sv.needs && sv.needs.tracks) || []).forEach(t => {
      (autoWho[t] = autoWho[t] || []).push(sv.name || uiText('a server'));
    });
  });
  const c = el('div', 'card');
  c.innerHTML = `<h2>${uiText('Shared for download')}</h2>`
    + '<div class="tiny dim" style="margin-bottom:10px">' + uiText("A player who does not have your track cannot join, and the game will not send it to them. Share or stop each imported track below. The hosted server's track starts shared so joiners can download it; Stop sharing turns that off. Copy the link; they paste it into ")
    + '<b>' + uiText('Server browser → Fetch from ACECM') + '</b>' + uiText('. Stock tracks everyone already has are not listed.') + '</div>';
  // ⚠ TWO links, labelled by who they are for. Handing out one LAN address and
  // telling people to "swap in your public IP" is how a share link that cannot
  // possibly work gets sent to a friend on another network - the server list
  // reaches them through the lobby without touching this PC, so everything
  // looks fine right up until the download.
  function linkRow(label, url, note, primary) {
    const wrap = el('div');
    wrap.style.marginBottom = '10px';
    wrap.append(el('div', 'tiny dim', label));
    const box = el('div', 'row wrap');
    const inp = el('input');
    inp.readOnly = true;
    inp.value = url;
    inp.style.minWidth = '18em';
    inp.onclick = () => inp.select();
    const copy = el('button', 'sm' + (primary ? ' primary' : ''), uiText('Copy'));
    copy.onclick = async () => {
      try { await navigator.clipboard.writeText(url); } catch (e) {}
      toast(uiText('Copied {0}', url));
    };
    box.append(inp, copy);
    wrap.append(box);
    if (note) wrap.append(el('div', 'tiny dim', note));
    return wrap;
  }

  if (share.public_url) {
    c.append(linkRow(uiText('For anyone outside your network'), share.public_url,
      esc(share.public_note || ''), true));
  } else if (share.public_note) {
    c.append(el('div', 'tiny dim', esc(share.public_note)));
  }
  if (share.lan_url) {
    c.append(linkRow(uiText('For someone on your own network'), share.lan_url,
      uiText('Open {0} in Windows Firewall. Keep ACECM open during the download.', `<b>TCP ${esc(share.port)}</b>`), !share.public_url));
  }
  if (share.lan_url || share.public_url) {
    c.append(el('div', 'tiny dim',
      uiText('Joining also requires {0} for the game server. For internet access, forward ports {1} and {2} to this PC.',
        '<b>TCP+UDP 9700</b>', `<b>${esc(share.port)}</b>`, '<b>9700</b>')));
  }
  if (!rows.length) {
    c.append(el('div', 'empty', uiText('No imported tracks yet')));
  } else {
    rows.forEach(([name, folder]) => {
      const row = el('div', 'chk');
      const auto = (autoWho[folder] || []);
      const on = auto.length || !!shared[folder];
      const why = auto.length
        ? uiText('shared for {0}', auto.join(', '))
        : (shared[folder] ? uiText('shared manually') : uiText('not needed by any server yet'));
      row.innerHTML = `<span class="name"><b>${esc(name)}</b>`
        + `<div class="tiny dim">${esc(folder)} — ${esc(why)}</div></span>`
        + `<span class="pill ${on ? 'on' : 'off'}"><i class="dot"></i>`
        + `${on ? uiText('shared') : uiText('idle')}</span>`;
      row.append(shareTrackBtn(folder, name, on));
      c.append(row);
    });
  }

  // ⚠ Cars too. A modded car is as much a reason a join is refused as a
  // missing track - the backend even answers with `missing_cars` - and the
  // delivery side already handled them; there was simply no way to say "share
  // this one", so nobody could ever download a car from you.
  const mods = [...new Set([].concat(
    ((await api('mods?side=client')).mods || []).map(m => m.name),
    ((await api('mods?side=server')).mods || []).map(m => m.name)))].sort();
  const sharedMods = {};
  (reg.servers || []).forEach(e => (e.required_mods || []).forEach(
    m => { sharedMods[m] = e; }));

  c.append(el('div', 'tiny dim', `<b style="color:var(--fg)">${uiText('Car mods')}</b>`));
  if (!mods.length) {
    c.append(el('div', 'empty', uiText('No car mods installed')));
  } else {
    mods.forEach(name => {
      const row = el('div', 'chk');
      const on = !!sharedMods[name];
      row.innerHTML = `<span class="name"><b>${esc(name)}</b></span>`
        + `<span class="pill ${on ? 'on' : 'off'}"><i class="dot"></i>`
        + `${on ? uiText('shared') : uiText('not shared')}</span>`;
      const b = el('button', on ? 'sm danger' : 'sm primary',
                   on ? uiText('Stop sharing') : uiText('Share'));
      b.onclick = async () => {
        if (on) {
          const e = sharedMods[name];
          const keep = (e.required_mods || []).filter(m => m !== name);
          // an entry that shared only this car has nothing left to offer
          if (!keep.length && !(e.required_tracks || []).length) {
            await api('registry/delete', { id: e.id });
          } else {
            await api('registry/save', { ...e, required_mods: keep });
          }
          toast(uiText('No longer shared'));
        } else {
          const r = await api('registry/save', {
            name: `${name} (car mod)`,
            description: `Car mod ${name} shared by this host`,
            required_mods: [name], public: true,
          });
          toast(r && r.error ? r.error : uiText('{0} is now downloadable', name),
                !!(r && r.error));
        }
        contentPage();
      };
      row.append(b);
      c.append(row);
    });
  }
  p.append(c);
}

async function copyText(text, label) {
  const t = String(text || '');
  if (!t) { toast(uiText('Nothing to copy'), true); return; }
  try {
    await navigator.clipboard.writeText(t);
    toast(uiText('Copied {0}', label || t));
  } catch (e) {
    toast(uiText('Could not copy'), true);
  }
}

/* api() for handlers that run long (archive rewrites, downloads, installs):
   api() gives up after 12 s while the server keeps working, and the page
   then reported a still-running job as failed - or as done. */
async function apiLong(path, body, ms) {
  const opt = body ? { method: 'POST', body: JSON.stringify(body) } : {};
  const ctrl = new AbortController();
  const t = setTimeout(() => ctrl.abort(), ms || 30 * 60 * 1000);
  const tok = adminToken();
  const headers = tok ? { 'X-ACECM-Token': tok } : {};
  try {
    const r = await fetch('/api/' + path, { ...opt, headers, signal: ctrl.signal });
    const j = await r.json().catch(() => ({ error: uiText('bad response') }));
    if (r.status === 401 && j && j.need_token) {
      if (askForToken()) return apiLong(path, body, ms);
      return j;
    }
    if (j && j.error && !j.need_confirm) toast(j.error, true);
    return j;
  } catch (e) {
    const msg = (e && e.name === 'AbortError')
      ? uiText('{0} timed out', path) : String(e && e.message || e);
    return { error: msg };
  } finally {
    clearTimeout(t);
  }
}

function dropId() {
  if (crypto.randomUUID) return crypto.randomUUID();
  return 'xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx'.replace(/[xy]/g, c => {
    const r = Math.random() * 16 | 0;
    return (c === 'x' ? r : (r & 0x3 | 0x8)).toString(16);
  });
}

/* ⚠ Our OWN confirmation, because window.confirm() is not reliable here.
   The embedded webview returns FALSE from confirm() without ever showing a
   dialog, so every `if (!await ask(...)) return;` in this file silently did
   nothing - delete a profile, deploy a track, restore a backup, launch the
   game: all dead, with no error to explain it. This renders a real element,
   so it cannot be suppressed by the host.
   Returns a promise; call it as `if (!await ask(msg)) return;`. */
function ask(msg, okLabel) {
  return new Promise(resolve => {
    const veil = el('div', 'pk-veil ask-veil');
    const box = el('div', 'pk-box ask-box');
    const body = el('div', 'ask-msg');
    // the messages carry newlines and bullets - keep them readable
    body.textContent = String(msg == null ? '' : msg);
    const row = el('div', 'row ask-row');
    const no = el('button', 'sm', uiText('Cancel'));
    const yes = el('button', 'sm primary', okLabel || uiText('OK'));
    let done = false;
    const close = (val) => {
      if (done) return;
      done = true;
      removeEventListener('keydown', onKey, true);
      veil.remove();
      resolve(val);
    };
    const onKey = (e) => {
      if (e.key === 'Escape') { e.preventDefault(); close(false); }
      else if (e.key === 'Enter') { e.preventDefault(); close(true); }
    };
    no.onclick = () => close(false);
    yes.onclick = () => close(true);
    veil.onclick = (e) => { if (e.target === veil) close(false); };
    addEventListener('keydown', onKey, true);
    row.append(no, yes);
    box.append(body, row);
    veil.append(box);
    document.body.append(veil);
    yes.focus();
  });
}

// the .acemod install preview: what the package is, what it becomes
function acemodPrompt(r) {
  const a = r.acemod || {};
  let msg = uiText('Install {0} "{1}" from this .acemod?\n\nPackage {2} → {3} once rebuilt', a.kind === 'track' ? uiText('track') : uiText('car'), a.name || r.name, mb(a.size || 0), mb(a.out_bytes || 0))
    + (a.file_count === 1 ? uiText(' ({0} file', a.file_count || 0) : uiText(' ({0} files', a.file_count || 0))
    + (a.from_game ? uiText(', {0} taken from your game', a.from_game) : '') + ').';
  if (a.same_game_build === false) {
    msg += uiText('\n\nIt was made with another game build. If a file it needs from the game changed, the install stops; then ask for the .zip export.');
  }
  if (r.exists) {
    msg += r.same
      ? uiText('\n\nIt is already installed (same size) and will be replaced.')
      : uiText('\n\nAnother copy is installed and will be replaced.');
  }
  return ask(msg, uiText('Install'));
}

function overwritePrompt(r) {
  if (r && r.preview && r.acemod) return acemodPrompt(r);
  const name = (r && (r.label || r.name)) || uiText('this');
  if (r && r.same) {
    return ask(uiText('"{0}" is already installed and these files are the same.\n\nOverwrite it anyway?', name));
  }
  return ask(uiText('"{0}" is already installed, but these files are different.\n\nOverwrite the installed copy?', name));
}

async function finishIngest(payload) {
  let r = await apiLong('drop', payload);
  if (r && r.need_confirm) {
    if (!await overwritePrompt(r)) {
      if (payload.id) await api('drop', { id: payload.id, cancel: true });
      toast(uiText('Install cancelled'));
      return { ok: false, cancelled: true };
    }
    r = await apiLong('drop', { ...payload, overwrite: true });
  }
  return r;
}

/* ---- drop progress ------------------------------------------------------
   A dropped track is a gigabyte or more. It used to show one toast and then
   nothing at all for minutes, which is indistinguishable from the app having
   hung - so people drop the file again, and now two installs are running.

   ⚠ fetch() cannot report UPLOAD progress; only XMLHttpRequest exposes
   upload.onprogress. That is the whole reason this is not a fetch call.      */
function dropProgress() {
  let box = $('#dropprog');
  if (!box) {
    box = el('div');
    box.id = 'dropprog';
    box.innerHTML = '<div class="dp-what"></div>'
      + '<div class="dp-track"><div class="dp-bar"></div></div>'
      + '<div class="dp-detail tiny dim"></div>';
    document.body.append(box);
  }
  const bar = box.querySelector('.dp-bar');
  return {
    show(what) {
      box.classList.add('on');
      box.querySelector('.dp-what').textContent = what;
      bar.style.width = '0%';
      bar.classList.remove('indet');
      box.querySelector('.dp-detail').textContent = '';
    },
    set(frac, detail) {
      bar.classList.remove('indet');
      bar.style.width = Math.max(0, Math.min(1, frac)) * 100 + '%';
      if (detail != null) box.querySelector('.dp-detail').textContent = detail;
    },
    // the server side gives no byte-level feedback, so say so honestly with a
    // moving bar rather than a percentage we would be inventing
    busy(what, detail) {
      box.querySelector('.dp-what').textContent = what;
      bar.style.width = '100%';
      bar.classList.add('indet');
      if (detail != null) box.querySelector('.dp-detail').textContent = detail;
    },
    hide() { box.classList.remove('on'); },
  };
}

function mb(n) { return (n / 1048576).toFixed(1) + ' MB'; }

/* ---- the bar the whole app shows ---------------------------------------
   Installing content is the one thing here that runs for minutes, and it was
   only visible on the page that started it: navigate away mid-download and
   there was nothing anywhere saying the app was busy, which is why a working
   install read as a hang.

   ⚠ OWNERSHIP. A window-drop drives this bar directly from the upload's own
   byte counter, which is better than anything the server can tell us about
   that phase. So the poller stands aside while a local job holds it, rather
   than the two writing over each other every second.                       */
let _progOwner = null;      // 'local' while a drop is uploading
let _progRate = { done: 0, at: 0, v: 0 };

function progClaim(who) { _progOwner = who; }
function progRelease(who) { if (_progOwner === who) _progOwner = null; }

// fed from the live snapshot (liveOn in startProgressWatch), not its own poll
function pollProgress(p) {
  if (_progOwner) return;                       // a drop is driving it
  const prog = dropProgress();
  if (!p || !p.active) {
    // ⚠ hide unconditionally, not only after a run this poller saw start. A
    // drop drives the bar itself and hands it back; if that job finished
    // between two ticks the bar would otherwise stay on screen for ever.
    pollProgress._was = false;
    prog.hide();
    return;
  }
  const done = p.done || 0, total = p.total || 0;
  const now = Date.now();
  if (!pollProgress._was) {
    pollProgress._was = true;
    // ⚠ Seed the baseline with what is ALREADY done, not zero. We usually
    // arrive part-way through - the first poll of a download that has moved
    // 100 MB would otherwise divide all of it by one interval and claim
    // 100 GB/s. No rate until there are two samples to compare.
    _progRate = { done, at: now, v: 0 };
    prog.show(p.phase === 'download' ? uiText('Downloading content…')
      : p.phase === 'export' ? uiText('Exporting…') : uiText('Installing…'));
  }
  if (done > _progRate.done) {
    const inst = (done - _progRate.done) / Math.max(0.001, (now - _progRate.at) / 1000);
    _progRate.v = _progRate.v ? _progRate.v * 0.7 + inst * 0.3 : inst;
    _progRate.done = done; _progRate.at = now;
  }
  const left = (_progRate.v > 0 && total > done) ? (total - done) / _progRate.v : 0;
  const detail = [
    p.what,
    total ? uiText('{0} of {1}', mb(done), mb(total)) : null,
    _progRate.v > 0 ? `${mb(_progRate.v)}/s` : null,
    left > 2 ? uiText('{0}s left', Math.ceil(left)) : null,
  ].filter(Boolean).join(' · ');
  if (total) prog.set(done / total, detail);
  // no byte count for this phase - move the bar rather than invent a number
  else prog.busy(p.phase === 'download' ? uiText('Downloading content…')
                 : p.phase === 'export' ? uiText('Exporting…') : uiText('Installing…'),
                 p.what || '');
}

function startProgressWatch() {
  if (startProgressWatch._on) return;
  startProgressWatch._on = true;
  // ⚠ The bar used to run its own poller (0.7 s busy, 2.5 s idle). It now
  // reads the one live feed like everything else, so it cannot drift out of
  // step with the rest of the app or keep polling on its own.
  liveOn(s => pollProgress(s.progress));
}

/* Refresh NOW rather than on the next push. Without this the bar lagged
   behind the button that started the job, which reads as the click not
   having worked. */
function progKick() {
  liveKick();
}

function putFile(url, file, onProgress) {
  return new Promise(resolve => {
    const xhr = new XMLHttpRequest();
    xhr.open('POST', url);
    xhr.setRequestHeader('Content-Type', 'application/octet-stream');
    // ⚠ Carry the admin token like api() does. Without this, dragging a car
    // or track onto a server managed over Tailscale is refused with 401 - the
    // one upload path that bypassed the shared helper and so bypassed auth.
    const _tok = adminToken();
    if (_tok) xhr.setRequestHeader('X-ACECM-Token', _tok);
    xhr.upload.onprogress = e => {
      if (e.lengthComputable) onProgress(e.loaded, e.total);
    };
    xhr.onload = () => {
      let j;
      try { j = JSON.parse(xhr.responseText); }
      catch (e) { j = { error: uiText('upload failed ({0})', xhr.status) }; }
      resolve(j);
    };
    xhr.onerror = () => resolve({ error: uiText('upload failed - connection lost') });
    xhr.onabort = () => resolve({ error: uiText('upload cancelled') });
    xhr.send(file);
  });
}

async function uploadDropped(files) {
  const id = dropId();
  const prog = dropProgress();
  const total = files.reduce((n, f) => n + (f.size || 0), 0);
  let done = 0;
  const started = Date.now();
  prog.show(files.length === 1 ? uiText('Copying {0} file…', files.length)
            : uiText('Copying {0} files…', files.length));
  // the upload's own byte counter beats anything the server can report for
  // this phase, so hold the bar until the files are actually up
  progClaim('local');
  try {
    for (const f of files) {
      const r = await putFile(
        '/api/drop/part?id=' + encodeURIComponent(id)
        + '&name=' + encodeURIComponent(f.name),
        f,
        (loaded) => {
          const secs = Math.max(0.001, (Date.now() - started) / 1000);
          const rate = (done + loaded) / secs;
          const left = rate > 0 ? (total - done - loaded) / rate : 0;
          prog.set(total ? (done + loaded) / total : 0,
            uiText('{0} — {1} of {2}', f.name, mb(done + loaded), mb(total))
            + (rate ? ` · ${mb(rate)}/s` : '')
            + (left > 2 ? ' · ' + uiText('{0}s left', Math.ceil(left)) : ''));
        });
      if (!r.ok) { prog.hide(); return r; }
      done += f.size || 0;
    }
    // ⚠ Unpacking is the SLOW half for a big track - thousands of files and
    // several GB - and it used to show a bare "Installing…" for minutes,
    // which reads as a hang. Hand the bar back here: the upload is done, and
    // from now on only the server knows what is happening, which is exactly
    // what the global watcher reports. It also means the bar survives
    // navigating away mid-install.
    prog.busy(uiText('Installing…'), uiText('unpacking and registering the content'));
    progRelease('local');
    progKick();                     // hand straight over, no gap
    try {
      return await finishIngest({ id });
    } finally {
      // let the watcher paint the finished state rather than yanking the bar
      // out from under it
      progKick();
    }
  } finally {
    progRelease('local');
  }
}

function collectDropped(dt) {
  return new Promise(resolve => {
    const items = dt && dt.items ? [...dt.items] : [];
    const files = [];
    let pending = 0;
    const finish = () => { if (!pending) resolve(files); };
    const walk = (entry) => {
      if (!entry) return;
      if (entry.isFile) {
        pending++;
        entry.file(f => { files.push(f); pending--; finish(); },
                   () => { pending--; finish(); });
      } else if (entry.isDirectory) {
        const reader = entry.createReader();
        pending++;
        reader.readEntries(ents => {
          pending--;
          if ((ents || []).length > 40) files.tooMany = true;
          else (ents || []).forEach(walk);
          finish();
        }, () => { pending--; finish(); });
      }
    };
    const entries = items
      .map(i => i.webkitGetAsEntry && i.webkitGetAsEntry())
      .filter(Boolean);
    if (entries.length) {
      entries.forEach(walk);
      finish();
    } else {
      resolve([...(dt.files || [])]);
    }
  });
}

function refreshOpenPage() {
  if (_page === 'drive') drivePage();
  else if (_page === 'content') contentPage();
  else if (_page === 'cars') carsPage();
  else if (_page === 'tracks') tracksPage();
  else if (_page === 'servers') serversPage();
}

function ingestToast(r) {
  if (r && r.cancelled) return;
  if (r && r.need_confirm) return;
  if (!r || r.error) {
    toast((r && (r.error || r.warning)) || uiText('Install failed'), true);
    return;
  }
  if (r.kind === 'map') {
    toast(uiText('The track editor opens the map'));
    return;
  }
  if (r.kind === 'track') {
    toast(r.warning
      ? uiText('Installed {0} — {1}', r.display_name || r.folder, r.warning)
      : uiText('Installed track {0}', r.display_name || r.folder), !!r.warning);
    refreshOpenPage();
    return;
  }
  const n = (r.installed || []).length;
  toast(r.warning || uiText('Installed {0} file(s) on client and server', n), !!r.warning);
  refreshOpenPage();
}

function bindDropAnywhere() {
  const veil = $('#dropveil');
  if (!veil || veil.dataset.bound) return;
  veil.dataset.bound = '1';
  let depth = 0;
  const hasFiles = (e) => {
    const t = e.dataTransfer;
    return !!(t && [...(t.types || [])].includes('Files'));
  };
  document.addEventListener('dragenter', e => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth++;
    const say = veil.querySelector('div');
    if (say) say.textContent = _page === 'convert'
      ? uiText('Drop an Assetto Corsa mod .zip or .7z to convert it')
      : uiText('Drop a car mod or track pack to install');
    veil.classList.add('on');
  });
  document.addEventListener('dragover', e => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
  });
  document.addEventListener('dragleave', e => {
    if (!hasFiles(e)) return;
    depth = Math.max(0, depth - 1);
    if (!depth) veil.classList.remove('on');
  });
  document.addEventListener('drop', async e => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    e.stopPropagation();
    depth = 0;
    veil.classList.remove('on');
    const files = await collectDropped(e.dataTransfer);
    if (files.tooMany || files.length > 40) {
      toast(uiText('Unpacked tracks are too large to drop as a folder — export a .tar from Content and drop that'), true);
      return;
    }
    if (!files.length) { toast(uiText('Nothing to install'), true); return; }
    // on Convert, an archive is an AC1 mod to convert, not an EVO mod to install
    if (_page === 'convert' && files.every(cvIsArchive)) { await cvDropImport(files); return; }
    // AMD's FSR / NVIDIA's DLSS DLLs (or their zip) belong beside evoview,
    // from any page
    if (evoIsUpscalerDrop(files)) { await evoAddDlls(files); return; }
    toast(uiText('Installing {0}…', files.map(f => f.name).join(', ')));
    const r = await uploadDropped(files);
    ingestToast(r);
    if (r && r.ok && _page === 'content') contentPage();
  });
}

function shareTrackBtn(folder, label, on) {
  const b = el('button', on ? 'sm danger' : 'sm primary',
               on ? uiText('Stop sharing') : uiText('Share'));
  b.onclick = async (ev) => {
    if (ev) ev.stopPropagation();
    const r = await api('share/track', {
      folder, share: !on, label: label || folder,
    });
    if (!(r && r.error)) {
      toast(on ? uiText('No longer shared') : uiText('{0} is now downloadable', label || folder));
    }
    contentPage();
  };
  return b;
}

function libRow(item, shareUrl, acemod) {
  const row = el('div', 'chk');
  const cars = (item.cars || []).map(x => esc(x.label || x.id)).join(', ');
  const sub = item.kind === 'car'
    ? ((item.size_mb || 0) + ' MB'
      + (cars ? ' · ' + cars : '')
      + (item.client_ok ? '' : ' · ' + uiText('not on client'))
      + (item.server_ok ? '' : ' · ' + uiText('not on server')))
    : ((item.size_mb ? item.size_mb + ' MB · ' : '')
      + esc(item.folder || item.name)
      + (item.layout ? ' · ' + esc(item.layout) : '')
      + (item.files ? ' · ' + uiText('{0} files', item.files) : ''));
  const ready = item.kind === 'car' ? !!item.ok : !!item.ok;
  row.innerHTML =
    `<span class="name"><b>${esc(item.label || item.name)}</b>`
    + ` <span class="pill ${item.kind === 'track' ? 'acecm' : 'off'}">`
    + `${item.kind === 'track' ? uiText('track') : item.kind === 'car' ? uiText('car') : item.kind}</span>`
    + (item.shared ? ` <span class="pill on">${uiText('shared')}</span>` : '')
    + `<div class="tiny dim">${sub}`
    + (item.issues || []).map(i =>
      `<br><span style="color:var(--gold)">${esc(i)}</span>`).join('')
    + (item.error
      ? `<br><span style="color:var(--gold)">${esc(item.error)}</span>` : '')
    + `</div></span>`
    + `<span class="pill ${ready ? 'on' : 'warn'}"><i class="dot"></i>`
    + `${ready ? uiText('ready') : uiText('incomplete')}</span>`;
  const act = el('div', 'lib-act');
  const doExport = async (format) => {
    toast(format === 'acemod'
      ? uiText('Packing {0} — a car takes 10-20 s, a track longer…', item.name)
      : uiText('Exporting — a track pack can take a minute…'));
    const pending = apiLong('library/export',
                            { kind: item.kind, name: item.name, format });
    progKick();                     // the bar shows the packing steps
    const r = await pending;
    if (r && r.ok) {
      toast(uiText('Saved {0}', r.path || uiText('to Downloads'))
        + (r.size && r.raw_bytes
          ? ` (${mb(r.raw_bytes)} → ${mb(r.size)}, ${r.secs} s)` : ''));
      copyText(r.path, r.path);
    }
  };
  const plain = item.kind === 'track' ? '.tar' : '.zip';
  const exp = el('button', 'sm', acemod ? uiText('Export') : uiText('Export {0}', plain));
  exp.title = acemod
    ? uiText("Save a compressed .acemod to Downloads: files the game already has are left out and rebuilt from the installer's game (ACECM installs it)")
    : (item.kind === 'track'
      ? uiText('Save the multiplayer .tar (same file Get content downloads)')
      : uiText('Save a zip of .kspkg + .json'));
  exp.onclick = (ev) => { ev.stopPropagation(); doExport(acemod ? 'acemod' : 'zip'); };
  let expPlain = null;
  if (acemod) {
    expPlain = el('button', 'sm', plain);
    expPlain.title = item.kind === 'track'
      ? uiText('Export as .tar: the plain multiplayer pack, for people without ACECM')
      : uiText('Export as .zip: the plain .kspkg + .json, for people without ACECM');
    expPlain.onclick = (ev) => { ev.stopPropagation(); doExport('zip'); };
  }
  const copy = el('button', 'sm', uiText('Copy'));
  copy.title = uiText('Copy the name friends use (folder / mod id)');
  copy.onclick = async (ev) => {
    ev.stopPropagation();
    const r = await api('library/clip?kind=' + encodeURIComponent(item.kind)
      + '&name=' + encodeURIComponent(item.name));
    const v = (r && r.variants) || {};
    // name first — that is what a pack / share entry uses
    await copyText(v.name || item.name, v.name || item.name);
  };
  const pathB = el('button', 'sm', uiText('Path'));
  pathB.title = uiText('Copy the install path');
  pathB.onclick = async (ev) => {
    ev.stopPropagation();
    const r = await api('library/clip?kind=' + encodeURIComponent(item.kind)
      + '&name=' + encodeURIComponent(item.name));
    await copyText((r && r.path) || item.path, uiText('path'));
  };
  const shareB = item.kind === 'track'
    ? shareTrackBtn(item.folder || item.name, item.label || item.name,
                    !!item.shared)
    : null;
  let link = null;
  if (item.shared && shareUrl) {
    link = el('button', 'sm', uiText('Link'));
    link.title = uiText('Copy the Get content share URL');
    link.onclick = (ev) => {
      ev.stopPropagation();
      copyText(shareUrl, shareUrl);
    };
  }
  const rm = el('button', 'sm danger', uiText('Delete'));
  rm.onclick = async (ev) => {
    ev.stopPropagation();
    const what = item.kind === 'track'
      ? uiText('Delete track "{0}"?\n\nRemoves the imported files. Stock tracks are not touched.', item.label)
      : uiText('Delete car "{0}" from client and server?', item.name);
    if (!await ask(what)) return;
    const r = await apiLong('library/remove',
                            { kind: item.kind, name: item.name });
    toast(r && r.ok ? uiText('Removed {0}', item.name) : (r.error || uiText('Delete failed')),
          !(r && r.ok));
    contentPage();
  };
  act.append(exp);
  if (expPlain) act.append(expPlain);
  act.append(copy, pathB);
  if (shareB) act.append(shareB);
  if (link) act.append(link);
  act.append(rm);
  row.append(act);
  return row;
}

async function libraryCard(p) {
  const lib = await api('library');
  const c = el('div', 'card');
  const cars = lib.cars || [];
  const tracks = lib.tracks || [];
  c.innerHTML = `<h2>${uiText('Installed mods · {0}', lib.total ?? (cars.length + tracks.length))}</h2>`
    + '<div class="tiny dim" style="margin-bottom:10px">'
    + uiText('Drop {0}, a car archive ({1}) or a multiplayer track pack ({2}) on any page.',
      '<code>.acemod</code>', '<code>.kspkg</code> + <code>.json</code>', '<code>.tar</code>')
    + ' ' + uiText('Export saves a compressed {0} to Downloads. The recipient’s game supplies the files it already has, making converted cars about ten times smaller. Use {1} for players without ACECM.',
      '<code>.acemod</code>', '<code>.zip</code> / <code>.tar</code>') + '</div>';
  const tools = el('div', 'row wrap lib-tabs');
  const pick = el('button', 'primary', uiText('Install from file'));
  const inp = el('input');
  inp.type = 'file';
  inp.multiple = true;
  inp.accept = '.acemod,.acemap,.zip,.7z,.tar,.kspkg,.json,.tgz';
  inp.style.display = 'none';
  pick.onclick = () => inp.click();
  inp.onchange = async () => {
    const files = [...(inp.files || [])];
    if (!files.length) return;
    toast(uiText('Installing {0}…', files.map(f => f.name).join(', ')));
    const r = await uploadDropped(files);
    ingestToast(r);
    contentPage();
  };
  let filter = 'all';
  const tabAll = el('button', 'sm primary', `${uiText('All')} <span class="n">${cars.length + tracks.length}</span>`);
  const tabCars = el('button', 'sm', `${uiText('Cars')} <span class="n">${cars.length}</span>`);
  const tabTr = el('button', 'sm', `${uiText('Tracks')} <span class="n">${tracks.length}</span>`);
  const list = el('div');
  const setTab = (name) => {
    filter = name;
    tabAll.className = name === 'all' ? 'sm primary' : 'sm';
    tabCars.className = name === 'car' ? 'sm primary' : 'sm';
    tabTr.className = name === 'track' ? 'sm primary' : 'sm';
    list.innerHTML = '';
    const rows = name === 'car' ? cars
      : name === 'track' ? tracks
      : cars.concat(tracks);
    if (!rows.length) {
      list.append(el('div', 'empty',
        name === 'track' ? uiText('No imported tracks')
        : name === 'car' ? uiText('No car mods') : uiText('Nothing installed yet — drop a pack')));
      return;
    }
    rows.forEach(it => list.append(libRow(it, lib.share_url, !!lib.acemod)));
  };
  tabAll.onclick = () => setTab('all');
  tabCars.onclick = () => setTab('car');
  tabTr.onclick = () => setTab('track');
  const tabs = el('div', 'seg');
  tabs.append(tabAll, tabCars, tabTr);
  tools.append(pick, inp, tabs);
  c.append(tools, list);
  p.append(c);
  setTab('all');
}

async function contentPage() {
  const p = $('#page');
  p.innerHTML = '';

  // Fetching from a host goes FIRST. It was third, which is fine in the DOM
  // and useless on screen: the installed-mods card above it is 42 rows tall,
  // so anything after it is off the bottom of the page.
  p.append(fetchHostCard());
  // Then the library: install, export, delete, copy. Host/share stay below.
  await libraryCard(p);
  await shareCard(p);
  // --- custom track deploy -------------------------------------------------
  const td = await api('trackdeploy');

  /* Tracks you already imported, deployable straight to the server.

     ⚠ This is the normal case and it had no button anywhere: the list below
     only shows slot-borrow packages, so a track imported in EvoForge could
     not be hosted from the UI at all - while the server refused to start,
     telling you to "deploy it from Content". */
  const ic = el('div', 'card');
  const imported = (td.imported || []).filter(t => t.ok);
  ic.innerHTML = `<h2>${uiText('Host a custom track')} &middot; ${imported.length}</h2>`
    + '<div class="tiny dim" style="margin-bottom:10px">' + uiText("Previously imported tracks. Deploy saves each track’s logic in the server archive under its own name and shares the track for friends to download. Stock tracks stay unchanged.") + '</div>'
    + `<div class="row wrap" style="margin-bottom:10px">`
    + `<span class="pill ${td.server_running ? 'bad' : 'on'}"><i class="dot"></i>`
    + `${uiText('server')} ${td.server_running ? uiText('RUNNING — stop it first') : uiText('stopped')}</span>`
    + `<span class="pill ${td.backup ? 'on' : 'off'}"><i class="dot"></i>`
    + `${td.backup ? uiText('backup ready') : uiText('no backup yet')}</span></div>`;
  if (!imported.length) {
    ic.append(el('div', 'empty',
      uiText('No imported tracks in Saved Games\\ACE\\mods')));
  } else {
    imported.forEach(t => {
      const row = el('div', 'chk');
      row.innerHTML = `<span class="name"><b>${esc(t.display_name)}</b>`
        + `<div class="tiny dim">${esc(t.folder)} · ${uiText('layout')} `
        + `${esc(t.layout || '?')} · ${uiText('{0} file(s)', t.files)}</div></span>`;
      const go = el('button', 'sm primary', uiText('Deploy to server'));
      go.disabled = td.server_running;
      go.title = td.server_running
        ? uiText('Stop the server first — it holds content.kspkg open')
        : uiText('Install at its own paths and publish it for download');
      go.onclick = async () => {
        if (!await ask(uiText('Deploy "{0}" to the server?\n\nIt is installed under its own name, so no stock track is overwritten, and it is published so players can download it.', t.display_name)))
          return;
        toast(uiText('Deploying — this rewrites a 300 MB archive, please wait…'));
        const r = await apiLong('trackdeploy/deploy',
                                { path: t.path, native: 1 });
        toast(r.ok ? uiText('Deployed as "{0}" — {1} game modes', r.display_name, r.modes)
                   : (r.error || uiText('Deploy failed')), !r.ok);
        contentPage();
      };
      row.append(go);
      ic.append(row);
    });
  }
  const rrow = el('div', 'row');
  rrow.style.marginTop = '10px';
  const rest = el('button', 'sm danger', uiText('Undo last deploy'));
  rest.disabled = !td.backup;
  rest.title = uiText('Put the server archive back the way it was before the last deploy');
  rest.onclick = async () => {
    if (!await ask(uiText('Restore the server archive from the backup taken before deploy?')))
      return;
    const r = await apiLong('trackdeploy/restore', {});
    toast(r.ok ? uiText('Archive restored') : (r.error || uiText('Restore failed')), !r.ok);
    contentPage();
  };
  rrow.append(rest);
  const redec = el('button', 'sm', uiText('Redeclare wiped tracks'));
  redec.title = uiText("A Kunos content update replaces content.kspkg wholesale, which erases tracks.table rows for every custom track even though the track's own files survive. This re-registers whatever got wiped, with no other tool needed.");
  redec.onclick = async () => {
    toast(uiText('Checking for tracks wiped by the last update…'));
    const dry = await api('trackdeploy/redeclare', { dry_run: 1 });
    if (!dry.ok && !dry.candidates) {
      toast(dry.error || uiText('Could not check tracks.table'), true);
      return;
    }
    const n = (dry.candidates || []).length;
    if (n === 0) {
      toast(uiText('Nothing to redeclare — every loose track is already registered'));
      return;
    }
    const names = dry.candidates.map(c => c.display_name).join(', ');
    if (!await ask(uiText('{0} track(s) missing from tracks.table:\n\n{1}\n\nRe-register them now? This rewrites a 300 MB archive.', n, names)))
      return;
    toast(uiText('Redeclaring — please wait…'));
    const r = await apiLong('trackdeploy/redeclare', {});
    if (r.error) { toast(r.error, true); contentPage(); return; }
    const okN = (r.redeclared || []).length;
    const failN = (r.failed || []).length;
    toast(failN === 0
      ? uiText('Redeclared {0} track(s)', okN)
      : uiText('Redeclared {0}, {1} failed — see log', okN, failN), failN > 0);
    contentPage();
  };
  rrow.append(redec);
  const redecC = el('button', 'sm', uiText('Redeclare on client too'));
  redecC.title = uiText("The client keeps its own separate content.kspkg with its own tracks.table - fixing the server's copy does not fix single-player Practice/Custom Session, which reads this one instead.");
  redecC.onclick = async () => {
    toast(uiText('Checking the client archive for tracks wiped by the last update…'));
    const dry = await api('trackdeploy/redeclare_client', { dry_run: 1 });
    if (!dry.ok && !dry.candidates) {
      toast(dry.error || uiText('Could not check the client tracks.table'), true);
      return;
    }
    const n = (dry.candidates || []).length;
    if (n === 0) {
      toast(uiText('Nothing to redeclare — every loose track is already registered on the client'));
      return;
    }
    if (!await ask(uiText("{0} track(s) missing from the client's tracks.table:\n\n{1}\n\nRe-register them now?", n, dry.candidates.join(', '))))
      return;
    toast(uiText('Redeclaring on the client — please wait…'));
    const r = await apiLong('trackdeploy/redeclare_client', {});
    if (r.error) { toast(r.error, true); return; }
    const okN = (r.redeclared || []).length;
    const failN = (r.failed || []).length;
    toast(failN === 0
      ? uiText('Redeclared {0} track(s) on the client', okN)
      : uiText('Redeclared {0}, {1} failed — see log', okN, failN), failN > 0);
  };
  rrow.append(redecC);
  ic.append(rrow);
  p.append(ic);

  // --- cross-side audit ----------------------------------------------------
  // Cars need the same .kspkg + .json on BOTH sides. They drift apart easily,
  // and the symptom (car missing from the list) does not point at the cause.
  const au = await api('mods/audit');
  const ac = el('div', 'card');
  ac.innerHTML = `<h2>${uiText('Server vs client')} &middot; `
    + `${au.problems ? uiText('{0} problem(s)', au.problems) : uiText('all matched')}</h2>`
    + `<div class="tiny dim" style="margin-bottom:10px">`
    + `${uiText('server')} <code>${esc(au.server_dir || '')}</code><br>`
    + `${uiText('client')} <code>${esc(au.client_dir || '')}</code><br>`
    + uiText('The game server and client need identical {0} files. Sync copies both files. It only overwrites files of a different size if you force it. Stop the dedicated server first if a .kspkg file is locked.',
      '<code>.kspkg</code> + <code>.json</code>') + '</div>';
  const syncRow = el('div', 'row wrap');
  syncRow.style.marginBottom = '10px';
  const sSrv = el('button', 'primary', uiText('Sync to server'));
  sSrv.title = uiText('Copy client mods onto the dedicated server');
  sSrv.onclick = async () => {
    const r = await apiLong('mods/sync', { direction: 'to_server' });
    toast(r.ok
      ? uiText('Copied {0} file(s), {1} problem(s) left', (r.copied || []).length, r.problems_after)
      : (r.error || (r.errors || []).join('; ') || uiText('Sync failed')), !r.ok);
    contentPage();
  };
  const sCli = el('button', null, uiText('Sync to client'));
  sCli.onclick = async () => {
    const r = await apiLong('mods/sync', { direction: 'to_client' });
    toast(r.ok
      ? uiText('Copied {0} file(s), {1} problem(s) left', (r.copied || []).length, r.problems_after)
      : (r.error || (r.errors || []).join('; ') || uiText('Sync failed')), !r.ok);
    contentPage();
  };
  const sBoth = el('button', null, uiText('Fill gaps both ways'));
  sBoth.onclick = async () => {
    const r = await apiLong('mods/sync', { direction: 'both' });
    toast(r.ok
      ? uiText('Copied {0} file(s), {1} problem(s) left', (r.copied || []).length, r.problems_after)
      : (r.error || (r.errors || []).join('; ') || uiText('Sync failed')), !r.ok);
    contentPage();
  };
  syncRow.append(sSrv, sCli, sBoth);
  ac.append(syncRow);
  (au.mods || []).forEach(m => {
    const row = el('div', 'chk');
    row.innerHTML = `<span class="name"><b>${esc(m.name)}</b>`
      + `<div class="tiny dim">${m.size_mb} MB`
      + (m.issues || []).map(i => `<br><span style="color:var(--gold)">${esc(i)}</span>`).join('')
      + `</div></span>`
      + `<span class="pill ${m.server_ok ? 'on' : 'off'}"><i class="dot"></i>${uiText('server')}</span>`
      + `<span class="pill ${m.client_ok ? 'on' : 'off'}"><i class="dot"></i>${uiText('client')}</span>`;
    if (m.fix) {
      const fx = el('button', 'sm primary', uiText('Fix'));
      fx.title = m.fix.what;
      fx.onclick = async () => {
        const r = await api('mods/fix', { name: m.name });
        toast(r.ok ? r.what : (r.error || uiText('Fix failed')), !r.ok);
        contentPage();
      };
      row.append(fx);
    }
    ac.append(row);
  });
  if (!(au.mods || []).length) ac.append(el('div', 'empty', uiText('No mods on either side')));
  p.append(ac);

  // --- install from a path (folders cannot be uploaded) --------------------
  const inst = el('div', 'card');
  inst.innerHTML = `<h2>${uiText('Install from a folder or file path')}</h2>`
    + '<div class="tiny dim" style="margin-bottom:10px">'
    + uiText('If drag and drop fails, paste the path to an {0} file, a car folder or ZIP containing {1}, a multiplayer track pack ({2}) or an unpacked track folder.',
      '<code>.acemod</code>', '<code>.kspkg</code> + <code>.json</code>', '<code>.tar</code>') + '</div>';
  const rowi = el('div', 'row');
  const inp = el('input');
  inp.placeholder = uiText('C:\\path\\to\\mod.acemod   or   mod.zip   or   mod.7z   or   track.tar   or   folder');
  inp.dataset.keep = '1';   // survives the page rebuilding under you
  const goPath = el('button', 'primary', uiText('Install'));
  rowi.append(inp, goPath);
  inst.append(rowi);
  goPath.onclick = async () => {
    const r = await finishIngest({ path: inp.value });
    ingestToast(r);
    contentPage();
  };
  p.append(inst);

  // --- AI lines ------------------------------------------------------------
  const sp = await api('splines');
  const sc = el('div', 'card');
  sc.innerHTML = `<h2>${uiText('AI lines')} &middot; `
    + `${uiText('{0}/{1} tracks ready', sp.ready_folders ?? 0, sp.folders ?? 0)}</h2>`
    + '<div class="tiny dim" style="margin-bottom:10px">' + uiText('The dedicated server does not ship racing-line files. Stock layouts are inside the game archive; custom tracks (Barber, Highlands) keep theirs in the import folder. Ship copies both next to the server so the AI lines are there on every hosted track.') + '</div>'
    + `<div class="row wrap" style="margin-bottom:10px">`
    + `<span class="pill ${sp.server ? 'on' : 'off'}"><i class="dot"></i>`
    + `${uiText('{0} on server', sp.server || 0)}</span>`
    + `<span class="pill"><i class="dot"></i>${uiText('{0} in imports', sp.imported || 0)}</span>`
    + `<span class="pill"><i class="dot"></i>${uiText('{0} in game archive', sp.archive || 0)}</span>`
    + `<span class="pill ${sp.missing ? 'warn' : 'on'}"><i class="dot"></i>`
    + `${uiText('{0} not copied yet', sp.missing || 0)}</span></div>`;
  const shipAll = el('button', 'primary',
    sp.missing ? uiText('Copy {0} missing line(s) to server', sp.missing) : uiText('Re-copy AI lines'));
  shipAll.onclick = async () => {
    toast(uiText('Copying AI lines — first run reads the game archive…'));
    const r = await apiLong('splines/ship', { all: 1 });
    toast(r.ok
      ? uiText('Copied {0}, {1} already there', r.copied_n || 0, r.skipped_n || 0)
      : (r.error || (r.errors || []).join('; ') || uiText('Ship failed')), !r.ok);
    contentPage();
  };
  sc.append(shipAll);
  if ((sp.missing_imports || []).length) {
    sc.append(el('div', 'tiny dim',
      uiText('Imports still missing on the server: {0}', sp.missing_imports.map(esc).join(', '))));
  }
  p.append(sc);

  // --- tracks --------------------------------------------------------------
  const t = await api('tracks/installed');
  const tc = el('div', 'card');
  tc.innerHTML = `<h2>${uiText('Installed tracks')}</h2>`
    + '<div class="tiny dim" style="margin-bottom:10px">' + uiText('AI needs both spline files per layout. The server package ships neither — they must be loose on disk, because content added to a .kspkg is invisible to the engine (it resolves paths by hash against the archive index).') + '</div>';
  (t.tracks || []).forEach(tr => {
    tr.layouts.forEach(l => {
      tc.append(el('div', 'chk',
        `<span class="name">${esc(tr.track)} <span class="dim">/ ${esc(l.layout)}</span></span>`
        + `<span class="pill ${l.ai_ready ? 'on' : 'warn'}"><i class="dot"></i>`
        + `${l.ai_ready ? uiText('AI ready') : (l.ideal_line ? uiText('no pitlane spline') : uiText('no ideal line'))}</span>`));
    });
  });
  if (!(t.tracks || []).length) tc.append(el('div', 'empty', uiText('No tracks found')));
  p.append(tc);

}
