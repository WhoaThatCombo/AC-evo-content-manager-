/* ACECM UI - drive. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* --------------------------------------------------------------- drive -- */
/* Content Manager's home: pick car + track + mode, then Drive walks the
   client into a dedicated session. EVO has no -car/-track launch flags. */
/* ⚠ The live Drive selection, kept across rebuilds of the page.
   drivePage() reconstructs `sel` from the SAVED pick, and the pick is only
   written when you press Drive/Join - so anything chosen and not yet started
   (sub-mode, server, car) was discarded whenever the page rebuilt itself,
   which it does after a capture finishes. That read as the app "jumping back
   to singleplayer and forgetting the car". */
let _driveSel = null;
let driveFilter = {
  car: '', track: '',
  sort: 'players',
  mode: '',          // '' every server, 'roam' free roam only, 'race' the rest
  hideFull: true,
  hideLocked: false,
  hasPlayers: false,
  haveTrack: false,
  haveCar: false,
  acecmOnly: false,
  directoryOnly: false,
};
let driveLocal = null;
// the server a typed address or a favourite resolved to - it is deliberately
// not in the captured list, so serverOf falls back to this
let directPicked = null;

async function drivePage() {
  /* ⚠ Declared HERE, at the top, not next to the code that reads them.
     paintModeBar() assigns pullBtn while it builds the Public-servers row,
     and it runs long before the bottom of this function is reached - so a
     `let` further down put the binding in the temporal dead zone and the
     whole page died with "Cannot access 'pullBtn' before initialization",
     but ONLY in the Online > Public servers sub-mode, which is why it
     survived a build. Anything a paint function touches belongs up here. */
  // Refresh-list button, when the Public servers sub-mode has built one.
  let pullBtn = null;
  // set once the Online panel exists; paintModeBar runs before it does
  let _onlReady = false;
  // bumped whenever something changes what the car LOOKS like
  let thumbBust = 0;
  const d = await api('drive');
  if (d && d.error && !d.cars) {
    $('#page').innerHTML = `<div class="err">${esc(d.error)}</div>`;
    return;
  }
  // Server car ids arrive interned - a pool plus indices into it - because
  // spelling them out for every server was three quarters of that payload.
  // Expand once, so every row/filter/search below still just sees a list of
  // ids. Mapping through the pool hands back the SAME string for each id
  // rather than 35k copies of 143 distinct ones.
  function expandPool(data) {
    const pool = data && data.car_pool;
    if (!pool || !Array.isArray(data.servers)) return;
    for (const s of data.servers) {
      if (Array.isArray(s.cars))
        s.cars = s.cars.map(i => (typeof i === 'number' ? pool[i] : i));
    }
  }
  expandPool(d);
  const pick = d.pick || {};
  const p = $('#page');
  p.innerHTML = '';

  const viaBar = el('div', 'drive-via');
  const wrap = el('div', 'drive');
  const carCol = el('div', 'card drive-col');
  const trkCol = el('div', 'card drive-col');
  const goCol = el('div', 'card drive-col drive-go');
  // Car and Track stack in one left column. As three equal columns they each
  // held a single row while owning two-thirds of the width, so the page was
  // mostly empty space with the session settings squeezed into the rest.
  const leftCol = el('div', 'drive-left');
  leftCol.append(carCol, trkCol);
  wrap.append(leftCol, goCol);
  p.append(viaBar, wrap);

  const sel = {
    /* ⚠ 'local' is a real sub-mode (Online > My servers). The old ternary
       collapsed anything that was not 'server' to 'sp', so a rebuild while
       you were on My servers dumped you into Single player. */
    via: ['server', 'local', 'roam'].includes(pick.via) ? pick.via : 'sp',
    // the Free roam tab: driving alone, its servers, your own ones
    roam: pick.via === 'roam',
    fr_start: pick.fr_place || '',
    fr_map: pick.fr_map || '',      // '' = Eifel
    fr_traffic: pick.fr_traffic || 'Medium',
    fr_traffic_mode: pick.fr_traffic_mode || 'Standard',
    fr_experience: pick.fr_experience || 'Realistic',
    fr_collisions: pick.fr_collisions !== false,
    server_id: pick.server_id || '',
    local_id: pick.local_id || '',
    server_ip: pick.server_ip || '',
    server_tcp_port: pick.server_tcp_port || 0,
    server_udp_port: pick.server_udp_port || 0,
    password: pick.password || '',
    car: pick.car || '',
    track_index: pick.track_index ?? 18,
    custom_track: pick.custom_track || '',
    game_mode: pick.game_mode || 'PRACTICE',
    weather: pick.weather || 'CLEAR',
    grip: pick.grip || 'OPTIMUM',
    tod_hour: pick.tod_hour ?? 13,
    num_opponents: pick.num_opponents ?? 10,
    skill_min: pick.skill_min ?? 80,
    skill_max: pick.skill_max ?? 95,
    aggressiveness: pick.aggressiveness || 'Safe',
    // (a pick from before there were grids has single_make alone)
    grid_mode: pick.grid_mode || (pick.single_make === false ? 'auto' : 'same'),
    grid: Array.isArray(pick.grid) ? pick.grid : [],
    grid_shuffle: !!pick.grid_shuffle,
    duration_min: pick.duration_min ?? 90,
    practice_min: pick.practice_min ?? 10,
    quali_min: pick.quali_min ?? 15,
    warmup_min: pick.warmup_min ?? 10,
    race_laps: pick.race_laps ?? 10,
    race_type: pick.race_type || 'LAPS',
    race_minutes: pick.race_minutes ?? 20,
    time_mult: pick.time_mult ?? 1,
    starting_position: pick.starting_position ?? 0,
  };
  /* ⚠ Carry the LIVE selection over a rebuild. The saved pick is only
     written on Drive/Join, so without this everything chosen since then was
     silently reverted whenever the page rebuilt - which it does on its own
     after a capture finishes. Only the fields the user actually picks are
     carried; everything else comes fresh from the server, so a rebuild still
     picks up new content and new servers.
     ⚠ Same object identity afterwards (Object.assign into `sel`, and `sel`
     stays the holder), because every paint closure below captures `sel`. */
  if (_driveSel) {
    for (const k of ['via', 'onlineVia', 'server_id', 'local_id', 'server_ip',
                     'server_tcp_port', 'server_udp_port', 'password', 'car',
                     'livery', 'track_index', 'custom_track', 'game_mode',
                     'favTab', 'roam', 'roamVia', 'fr_start', 'fr_traffic',
                     'fr_traffic_mode', 'fr_experience', 'fr_collisions']) {
      if (_driveSel[k] !== undefined && _driveSel[k] !== '' &&
          _driveSel[k] !== null) sel[k] = _driveSel[k];
    }
    if (_driveSel.fr_map !== undefined) sel.fr_map = _driveSel.fr_map;
    // ('' is a choice too: one of the game's own tracks)
    if (_driveSel.track_index !== undefined) sel.custom_track = _driveSel.custom_track || '';
  }
  _driveSel = sel;
  // ⚠ Must run again when the public list lands, not only here: the list is
  // fetched after this point now, so at page-build time there is nothing to
  // default to and "Join" would have had no server picked.
  function defaultServer() {
    if (sel.via !== 'server' || sel.server_id || sel.server_ip) return;
    const s0 = (d.servers || []).find(s => !sel.roam || s.free_roam);
    if (!s0) return;
    sel.server_id = s0.id;
    sel.server_ip = s0.server_ip;
    sel.server_tcp_port = s0.server_tcp_port;
    sel.server_udp_port = s0.server_udp_port;
  }
  defaultServer();
  const aiModes = d.ai_modes || ['INSTANT_RACE', 'RACE_WEEKEND'];

  // ⚠ looked up by id: the server list asks for the name of every car of
  // every server, 35,000 times per repaint
  let carMap = null, carMapOf = null;
  function carOf(id) {
    if (carMapOf !== d.cars) {
      carMapOf = d.cars;
      carMap = new Map();
      for (const c of d.cars || []) if (!carMap.has(c.id)) carMap.set(c.id, c);
    }
    return carMap.get(id) || null;
  }
  /* The track Drive will start. ⚠ A map goes by its name, as in the backend:
     the numbers move when a track is added, and shown by its number the page
     named another track than the one that started. */
  function pickedTrack() {
    return (d.tracks || []).find(t => sel.custom_track
      ? t.custom_track === sel.custom_track : t.index === sel.track_index) || null;
  }
  function serverOf() {
    const hit = (d.servers || []).find(s =>
      (sel.server_id && s.id === sel.server_id)
      || (sel.server_ip && s.server_ip === sel.server_ip
          && Number(s.server_tcp_port) === Number(sel.server_tcp_port))
    );
    if (hit) return hit;
    // ⚠ A directly-entered address is NOT in the captured list - that is the
    // whole point of it. Without this the card kept saying "Pick a public
    // server" for a server you had just successfully looked up.
    if (directPicked && directPicked.ip === sel.server_ip
        && Number(directPicked.tcp) === Number(sel.server_tcp_port)) {
      const p = directPicked;
      return {
        id: '', name: p.name, server_ip: p.ip,
        server_tcp_port: p.tcp, server_udp_port: p.udp || p.tcp,
        track: p.track || '', layout: p.layout || '',
        players: p.players || 0, max_players: p.max_players || 0,
        locked: !!p.locked, cars: p.cars || [], direct: true,
        note: p.note || '',
      };
    }
    return null;
  }
  function localOf() {
    return (d.local_servers || []).find(s => s.id === sel.local_id) || null;
  }
  function allowedCars() {
    const sv = sel.via === 'local' ? localOf() : serverOf();
    if ((sel.via !== 'server' && sel.via !== 'local') || !sv || !(sv.cars || []).length)
      return null;
    return new Set(sv.cars);
  }
  function carLabel(id) {
    const c = carOf(id);
    if (c && c.label) return c.label;
    return String(id || '')
      .replace(/^preset_/, '')
      .replace(/_mech_\d+$/, '')
      .replace(/_/g, ' ');
  }
  function carIsMod(id) {
    const c = carOf(id);
    if (c) return !!c.mod;
    return !/_mech_\d+$/.test(String(id || ''))
      || String(id || '').indexOf('preset_modded') >= 0;
  }
  function carAllowed(c, allow) {
    if (!allow) return true;
    if (allow.has(c.id) || (c.model && allow.has(c.model))) return true;
    for (const a of allow) {
      if (c.id && (c.id === a || a.indexOf(c.id) >= 0 || c.id.indexOf(a) >= 0))
        return true;
      if (c.model && (a.indexOf(c.model) >= 0 || c.model.indexOf(a) >= 0))
        return true;
    }
    return false;
  }
  function carsShort(s) {
    const cars = s.cars || [];
    if (!cars.length) return uiText('Any car');
    const mods = cars.filter(carIsMod).length;
    const base = cars.length === 1 ? carLabel(cars[0]) : uiText('{0} cars', cars.length);
    return base + (mods ? (mods === cars.length ? uiText(' · mods') : (mods === 1 ? uiText(' · {0} mod', mods) : uiText(' · {0} mods', mods))) : '');
  }
  function carsLine(s) {
    const cars = s.cars || [];
    if (!cars.length) return uiText('all cars');
    const names = cars.slice(0, 3).map(carLabel);
    let bit = names.join(', ');
    if (cars.length > 3) bit += ' +' + (cars.length - 3);
    const mods = cars.filter(carIsMod);
    if (mods.length)
      bit += mods.length === cars.length
        ? uiText(' · mods')
        : (mods.length === 1 ? uiText(' · {0} mod', mods.length) : uiText(' · {0} mods', mods.length));
    return bit;
  }

  /* Two top-level modes, not five buttons in a row. "Single player" and
     "Online" are the actual decision; which KIND of online (your own server
     vs the public list) is a second, smaller choice that only appears once
     you are online. The old bar put all three modes plus "Full browser" and
     "Refresh list" on one line, so the first thing the page asked you was a
     five-way question where only two answers were top-level.
     Online remembers the sub-mode you last used, so nothing moves under you. */
  const ONLINE = ['local', 'server'];
  const isOnline = () => ONLINE.includes(sel.via);
  if (!sel.onlineVia) sel.onlineVia = isOnline() ? sel.via : 'local';

  const modeRow = el('div', 'seg');
  const subRow = el('div', 'row subrow');

  function setVia(v) {
    sel.via = v;
    if (sel.roam) sel.roamVia = v;
    else if (ONLINE.includes(v)) sel.onlineVia = v;
    // a server picked in the other tab is not one of this tab's
    if (sel.roam && v === 'server') {
      const s = serverOf();
      if (s && !s.free_roam) {
        sel.server_id = sel.server_ip = '';
        sel.server_tcp_port = sel.server_udp_port = 0;
        defaultServer();
      }
    }
    paintModeBar();
    paintVia();
  }
  function paintModeBar() {
    modeRow.innerHTML = '';
    subRow.innerHTML = '';
    [['sp', uiText('Single player')], ['roam', uiText('Free roam')], ['online', uiText('Online')]].forEach(([v, lab]) => {
      const on = v === (sel.roam ? 'roam' : sel.via === 'sp' ? 'sp' : 'online');
      const b = el('button', 'sm' + (on ? ' primary' : ''), lab);
      b.onclick = () => {
        sel.roam = v === 'roam';
        if (sel.roam) sel.favTab = false;
        setVia(v === 'sp' ? 'sp' : v === 'roam' ? (sel.roamVia || 'server') : sel.onlineVia);
      };
      modeRow.append(b);
    });
    // the online sub-modes are tabs inside the Online panel (paintOnlTabs)
    subRow.style.display = 'none';
    if (_onlReady) paintOnlTabs();
  }
  viaBar.append(modeRow, subRow);
  paintModeBar();

  carCol.innerHTML = `<h2>${esc(uiText('Car'))}</h2>`;
  const carHead = el('div', 'drive-pick');
  const carSearch = el('input');
  carSearch.placeholder = uiText('Filter cars…');
  carSearch.value = driveFilter.car;
  const carList = el('div', 'list drive-list');
  const specsBox = el('div', 'car-specs');
  const liveryBox = el('div');
  liveryBox.style.marginTop = '10px';
  // ⚠ Directly under the SELECTED car, not after the list. The list is a
  // tall scrolling box of ~100 rows, so anything appended after it sits
  // below the fold and is invisible in normal use - which is exactly how
  // it was reported: "where do i pick the livery?"
  // ⚠ The search box and the list are built here but live in the picker
  // dialog. They stay in the DOM (hidden) rather than being created on
  // demand, because paintCars/paintTracks repaint them whether the dialog is
  // open or not - building them lazily would mean painting into nothing.
  carSearch.style.display = 'none';
  carList.style.display = 'none';
  carCol.append(carHead, specsBox, liveryBox, carSearch, carList);

  /* ---- livery -----------------------------------------------------------
     Colours come from the CAR's own design, never from the brand's folder:
     the brand list is a superset, and writing a colour the car does not offer
     crashes the game on load. Everything here is wrapped, because this column
     is the main screen and a fault in a nice-to-have must not take it down. */
  /* Headline numbers for the selected car, read from the game's own physics
     files (see carspecs.py). Power is DERIVED from the engine's torque curve
     and its boost, so it is close but not a manufacturer figure; top speed is
     the AI's hint and ignores a real limiter - both are labelled as such
     rather than presented as exact. A car we have nothing for (a mod, whose
     files live in its own package) simply shows no strip. */
  async function drawSpecs(carId) {
    specsBox.innerHTML = '';
    if (!carId) return;
    let sp = {};
    try {
      const r = await api('car/specs?preset=' + encodeURIComponent(carId));
      sp = (r && r.specs) || {};
    } catch (e) { return; }
    if (!Object.keys(sp).length) return;
    const bits = [];
    /* ⚠ `exact` means these came from the TRIM's own spec sheet in the game
       files, so they need no hedging. Only a car with no sheet (nearly every
       mod) falls back to numbers derived from the torque curve, and those
       keep the "~" and say so. */
    const exact = !!sp.exact;
    if (sp.power_hp) bits.push([uiText('Power'), (exact ? '' : '~') + sp.power_hp + ' hp',
      exact ? uiText("The game's own figure for this trim")
        : (sp.boost_bar ? uiText('Derived from the engine torque curve at {0} bar boost - approximate, not a manufacturer figure', sp.boost_bar) : uiText('Derived from the engine torque curve - approximate, not a manufacturer figure'))]);
    if (sp.mass_kg) bits.push([uiText('Weight'), sp.mass_kg + ' kg', '']);
    if (sp.accel_s) bits.push(['0-100', sp.accel_s + ' s', uiText("km/h, from the game's spec sheet")]);
    // ⚠ Spell the unit out. "PWR/WT 588 hp/t" reads as jargon and the number
    // looks wrong beside "382 hp" until you know it is scaled to a tonne.
    // "PER TONNE 588 hp" says what it is without needing the abbreviation.
    if (sp.hp_per_tonne) bits.push([uiText('Per tonne'), sp.hp_per_tonne + ' hp',
      uiText('Power-to-weight: {0} hp in {1} kg, so {2} hp per 1000 kg. Higher is quicker.', sp.power_hp || '?', sp.mass_kg || '?', sp.hp_per_tonne)]);
    if (sp.top_speed_kmh) {
      bits.push([uiText('Top spd'), sp.top_speed_kmh + ' km/h',
        uiText("The game's own figure for this trim")]);
    } else if (sp.top_speed_kmh_est) {
      bits.push([uiText('Top spd'), '~' + sp.top_speed_kmh_est,
        uiText("The AI's estimate, in km/h - it ignores a manufacturer limiter")]);
    }
    if (sp.drive) bits.push([uiText('Drive type'), sp.drive, '']);
    if (sp.gears) bits.push([uiText('Gears'), String(sp.gears), '']);
    if (sp.redline_rpm) bits.push([uiText('Redline'), Math.round(sp.redline_rpm / 100) / 10 + 'k',
      sp.redline_rpm.toLocaleString() + ' rpm']);
    bits.forEach(([k, v, tip]) => {
      const c = el('span', 'spec');
      c.innerHTML = `<b>${esc(k)}</b>${esc(v)}`;
      if (tip) c.title = tip;
      specsBox.append(c);
    });
  }

  async function drawLivery(carId) {
    liveryBox.innerHTML = '';
    if (!carId) return;
    try {
      const g = await api('livery');
      // the garage is keyed by MODEL; the picker's id is a preset
      const model = (((d.cars || []).find(c => c.id === carId)) || {}).model
                    || carId;
      const owned = ((g && g.cars) || []).find(c => c.model === model);
      // ⚠ SAY SO rather than showing nothing. A livery belongs to an owned
      // car, and only 9 of the 116 cars in this list are owned - so staying
      // silent meant the picker looked missing for almost every car you
      // clicked, which is exactly how it was reported.
      if (!owned) {
        /* ⚠ Offer the fix instead of only naming the problem. A livery is
           stored per owned car, so this used to be a dead end for almost
           every car in the list. ACECM can write the missing record from
           the state the GAME itself ships for that car, which is what this
           button does - for every car at once, not just this one. */
        const why = el('div', 'livery-head livery-none');
        why.textContent = uiText('no livery — this car has no garage record');
        const fix = el('button', 'sm', uiText('Add liveries for all cars'));
        fix.style.marginTop = '6px';
        fix.title = uiText("Writes a garage record for every car that has none, using the game's own default for that car. Cars you already own are left untouched.");
        fix.onclick = async ev => {
          ev.stopPropagation();
          fix.disabled = true;
          const was = fix.textContent;
          fix.textContent = uiText('Adding…');
          try {
            const r = await api('livery/populate', {});
            if (!r || !r.ok) {
              toast((r && r.error) || uiText('could not add liveries'), true);
              return;
            }
            toast(uiText("Added {0} car(s) to the garage", r.count));
            drawLivery(carId);
          } finally {
            fix.disabled = false;
            fix.textContent = was;
          }
        };
        liveryBox.append(why, fix);
        return;
      }
      const info = await api('livery?model=' + encodeURIComponent(model));
      const list = ((info && info.allowed) || {})['EXT SKIN'] || [];
      const names = (info && info.names) || {};
      if (!list.length) return;

      /* ⚠ A real <select>, not a disclosure row. The expanding list put a
         thirteen-item column under the car - and even collapsed it left a
         line of its own plus the dead space the card reserved for it. The
         colour is a one-line setting, so it looks like one. */
      const short = p => (p.split('\\').pop() || p)
        .replace(/\.oemmultilayercolor$/, '')
        .replace(/^[a-z0-9]+_paint_/, '').replace(/_/g, ' ');
      const cur = owned.slots['EXT SKIN'] || '';

      const row = el('label', 'livery-row');
      row.append(el('span', 'livery-lab', uiText('Livery')));
      const sel2 = el('select');
      sel2.title = uiText('Change this car’s colour');
      list.forEach(pth => {
        const o = document.createElement('option');
        o.value = pth;
        /* ⚠ The paint's OWN name first. Deriving a label from the filename
           works for Kunos ("bmw_paint_blue_zandvoort" -> "blue zandvoort")
           and fails for mods, whose files are ac1_paint_4 - the prefix strip
           left a bare "4" in the dropdown. */
        o.textContent = names[pth] || short(pth) || uiText('(unnamed)');
        if (pth === cur) o.selected = true;
        sel2.append(o);
      });
      const note = el('span', 'tiny dim livery-note');
      sel2.onchange = async () => {
        const pth = sel2.value;
        sel2.disabled = true;
        note.textContent = uiText('applying…');
        const r = await api('livery/apply', {
          file: owned.file, model: model, slot: 'EXT SKIN', color: pth,
        });
        sel2.disabled = false;
        if (r && r.ok) {
          note.textContent = uiText('saved — applies next game start');
          // the car is a different colour now: re-render this card's picture
          thumbBust = Date.now();
          paintSelected();
        } else {
          note.textContent = (r && r.error) || uiText('could not apply that colour');
          if (r && r.error) toast(r.error, true);
        }
      };
      row.append(sel2, note);
      liveryBox.append(row);
    } catch (e) {
      // never let this blank the Drive screen
      console.warn('livery picker unavailable', e);
    }
  }

  trkCol.innerHTML = `<h2>${esc(uiText('Track'))}</h2>`;
  const trkHead = el('div', 'drive-pick');
  const trkSearch = el('input');
  trkSearch.placeholder = uiText('Filter tracks…');
  trkSearch.value = driveFilter.track;
  const srvFilters = el('div', 'drive-srv-filters');
  srvFilters.style.display = 'none';
  const directBox = el('div', 'drive-direct');
  directBox.style.display = 'none';
  const trkList = el('div', 'list drive-list');
  // same as the car column: these are the picker's contents, parked here.
  // srvFilters is left alone - paintSrvFilters already owns its visibility
  // and only shows it for the public-server list.
  trkSearch.style.display = 'none';
  trkList.style.display = 'none';
  /* ⚠ The preview and the LIST are two different things and they live in
     two different places. The card under the car is only ever a picture of
     what is selected - track in Single player, the server's track online.
     Everything you act on (search, filters, the rows, direct connect) is
     joining, so it belongs beside the Join button on the right. Putting the
     whole lot under the car turned the left column into the busy half and
     left the pane holding one button. */
  const srvBox = el('div', 'drive-srvbox');
  srvBox.append(directBox, trkSearch, srvFilters, trkList);
  trkCol.append(trkHead, srvBox);

  /* ---- direct connect + favourites --------------------------------------
     The captured list only exists after launching the game and opening
     Multiplayer, which is a lot of ceremony for "a friend sent me an IP".
     Joining never needed the list - the address is enough - so this is about
     seeing what you are about to join, and keeping the ones you go back to. */
  let favs = [];
  let favsLoaded = false, favsLoading = false;

  function selectServer(info) {
    sel.server_id = '';                 // an address, not a captured entry
    sel.server_ip = info.ip;
    sel.server_tcp_port = info.tcp;
    sel.server_udp_port = info.udp || info.tcp;
    directPicked = info;
    paintSelected();
    paintVia();
  }

  /* ⚠ Select FIRST, enrich after. Finding out whether a host runs ACECM
     means waiting on a connection that, for a plain game server, only ends
     when it times out - seconds during which the card still showed the
     previous server and the click looked ignored. The address alone is
     enough to join, so commit to it immediately and fill in the name, track
     and cars if and when they arrive. */
  async function lookupAndSelect(target, quiet) {
    const t = (target || '').trim();
    if (!t) return null;
    const m = t.match(/^\s*(?:\w+:\/\/)?\[?([^\]\/\s]+?)\]?(?::(\d+))?\s*$/);
    if (!m) { toast(uiText('type an address, like 1.2.3.4:9700'), true); return null; }
    const ip = m[1], tcp = Number(m[2] || 9700);
    selectServer({ ip, tcp, udp: tcp, name: `${ip}:${tcp}`, cars: [],
                   pending: true });

    const r = await api('drive/direct', { target: t });
    if (!r || !r.ok) { toast((r && r.error) || uiText('could not read that'), true); return null; }
    // the user may have moved on while we were waiting
    if (sel.server_ip !== ip || Number(sel.server_tcp_port) !== tcp) return r;
    selectServer(r);
    if (!quiet) {
      toast(r.source === 'list' ? uiText("Found in your list — {0}", r.name)
        : r.source === 'acecm' ? uiText("ACECM host — {0}", r.name)
        : uiText("Ready to join {0}:{1} (details unknown)", r.ip, r.tcp));
    }
    return r;
  }

  async function paintDirect() {
    directBox.style.display = sel.via === 'server' ? '' : 'none';
    if (sel.via !== 'server') return;
    if (!directBox.dataset.ready) {
      directBox.dataset.ready = '1';
      const row = el('div', 'row wrap');
      const inp = el('input');
      inp.placeholder = uiText('Direct connect — 1.2.3.4:9700');
      inp.style.flex = '1';
      inp.style.minWidth = '12em';
      const go = el('button', 'sm primary', uiText('Connect'));
      const star = el('button', 'sm', '☆');
      star.title = uiText('Save this address to favourites');
      go.onclick = () => lookupAndSelect(inp.value);
      // Enter is what people actually press after typing an address
      inp.onkeydown = e => { if (e.key === 'Enter') go.onclick(); };
      star.onclick = async () => {
        const t = inp.value.trim()
          || (sel.server_ip ? `${sel.server_ip}:${sel.server_tcp_port}` : '');
        if (!t) { toast(uiText('type an address first'), true); return; }
        const r = await api('drive/fav/add', { target: t });
        if (!r || !r.ok) { toast((r && r.error) || uiText('could not save'), true); return; }
        favs = r.favourites || [];
        toast(uiText('Saved to Favourites'));
        paintOnlTabs();
      };
      row.append(inp, go, star);
      directBox.append(row);
    }
  }
  async function loadFavs() {
    if (favsLoading) return;
    favsLoading = true;
    const r = await api('drive/fav');
    favsLoading = false;
    favs = (r && r.favourites) || [];
    favsLoaded = true;
    paintOnlTabs();
    if (sel.via === 'server' && sel.favTab) paintServers();
  }

  /* Favourites are their own tab beside Public, like any server browser -
     they are joined exactly like a public server (by address), so the tab is
     via 'server' with favTab set, and everything downstream is unchanged. */
  function paintFavs(box) {
    favs.forEach(f => {
      const r = el('div', 'drive-row srv'
        + (sel.server_ip === f.ip
           && Number(sel.server_tcp_port) === Number(f.tcp) ? ' on' : ''));
      const t = el('div', 'grow');
      t.innerHTML = `<div class="name"><span class="nm">${esc(f.name)}</span></div>`
        + `<div class="tiny dim">${esc(f.ip)}:${f.tcp}</div>`;
      // ⚠ look it up again rather than trusting what was saved: the player
      // count and even the name will have moved on since it was pinned
      r.title = uiText('Double click joins');
      r.onclick = () => {
        const go = twice(f.ip + ':' + f.tcp);
        lookupAndSelect(`${f.ip}:${f.tcp}`, true).then(() => { paintServers(); if (go) driveBtn.click(); });
      };
      /* Fetch what this server needs, without going to the browser page and
         finding it in a list. Content only comes from a host running ACECM,
         and we cannot know whether it is until we ask - so the button is
         always here and says so plainly when the answer is no. */
      const get = el('button', 'sm', uiText('Get content'));
      get.title = uiText('Download the tracks and mods this server needs');
      /* ⚠ Go through contentFrom, the SAME path the browser list uses.
         This used to ask drive/direct instead, which answers the question
         "what am I about to join?" - and for any server present in the
         captured list it answers from that list and returns early, without
         ever asking the host whether it runs ACECM. So it came back with no
         base, and a favourite was told its host "is not sharing content
         through ACECM" while the identical server, found by searching the
         browser, downloaded fine. Favouriting a server is how you get it
         into that list, so this failed for essentially every favourite. */
      get.onclick = async ev => {
        ev.stopPropagation();
        get.disabled = true;
        const was = get.textContent;
        get.textContent = uiText('Checking…');
        try {
          await contentFrom({
            server_ip: f.ip,
            server_tcp_port: f.tcp,
            track: '',
          });
        } finally {
          get.disabled = false;
          get.textContent = was;
        }
      };
      const x = el('button', 'sm', '×');
      x.title = uiText('Remove from favourites');
      x.onclick = async ev => {
        ev.stopPropagation();
        const res = await api('drive/fav/remove', { id: f.id });
        favs = (res && res.favourites) || [];
        paintOnlTabs();
        paintServers();
      };
      const acts = el('div', 'acts');
      acts.append(get, x);
      r.append(trackThumb(''), t, el('div', 'cell dim', ''),
               el('div', 'cell dim', ''), acts);
      box.append(r);
    });
  }

  /* Two panes in the right column rather than one long scroll with a folded
     section at the bottom. Assists is a thing you set, not a thing you read
     past, so it gets equal billing and is always fully open once selected. */
  goCol.innerHTML = '';
  const paneTabs = el('div', 'panetabs seg');
  const sessionPane = el('div', 'pane');
  const assistPane = el('div', 'pane');
  assistPane.style.display = 'none';
  [['session', uiText('Session')], ['assists', uiText('Assists')]].forEach(([k, lab]) => {
    const b = el('button', 'sm' + (k === 'session' ? ' primary' : ''), lab);
    b.dataset.pane = k;
    b.onclick = () => {
      paneTabs.querySelectorAll('button').forEach(x =>
        x.classList.toggle('primary', x.dataset.pane === k));
      sessionPane.style.display = k === 'session' ? '' : 'none';
      assistPane.style.display = k === 'assists' ? '' : 'none';
    };
    paneTabs.append(b);
  });
  goCol.append(paneTabs, sessionPane, assistPane);
  const mode = el('select');
  (d.game_modes || []).forEach(m => {
    const o = el('option', null, enumLabel(m));
    o.value = m;
    if (m === sel.game_mode) o.selected = true;
    mode.append(o);
  });
  const weather = el('select');
  (d.weather || []).forEach(m => {
    const o = el('option', null, enumLabel(m));
    o.value = m;
    if (m === sel.weather) o.selected = true;
    weather.append(o);
  });
  /* ⚠ Three steps, not a slider. The game stores track grip as an enum -
     UIInitialGrip_GREEN / _FAST / _OPTIMUM - on the weather preset. The only
     continuous grip in the schema belongs to championship data, which this
     screen never writes, so a 0-100 slider here would be inventing a
     precision the save file cannot hold. */
  const grip = el('select');
  [['OPTIMUM', uiText('Optimum — rubbered in')],
   ['FAST', uiText('Fast — some rubber')],
   ['GREEN', uiText('Green — dusty, low grip')]].forEach(([v, lab]) => {
    const o = el('option', null, lab);
    o.value = v;
    if (v === sel.grip) o.selected = true;
    grip.append(o);
  });
  const hour = el('select');
  for (let h = 0; h < 24; h++) {
    const o = el('option', null, String(h).padStart(2, '0') + ':00');
    o.value = String(h);
    if (h === Number(sel.tod_hour)) o.selected = true;
    hour.append(o);
  }
  const mkf = (label, node) => {
    const l = el('label', 'f');
    l.append(el('span', null, label), node);
    return l;
  };
  const extras = el('div', 'drive-fields');
  /* ⚠ EXACTLY the values the game's own slider offers:
       <ks-slider values="[1,2,4,6,12,24,48]" data-setting="time_multiplier">
     Anything else makes the game show "undefined X" and apply no multiplier
     at all - which is what a free number field was doing here. */
  const tmult = el('select');
  [1, 2, 4, 6, 12, 24, 48].forEach(v => {
    const o = el('option', null, v + '×');
    o.value = String(v);
    if (Number(sel.time_mult) === v) o.selected = true;
    tmult.append(o);
  });
  if (![1, 2, 4, 6, 12, 24, 48].includes(Number(sel.time_mult))) {
    tmult.value = '1';
    sel.time_mult = 1;
  }
  tmult.title = uiText("How fast the clock runs. These are the only values the game accepts.");
  tmult.onchange = () => { sel.time_mult = Number(tmult.value); };
  // two columns: one tall stack of six selects pushed Drive below the fold
  const sessGrid = el('div', 'sess-grid');
  sessGrid.append(mkf(uiText('Game mode'), mode), mkf(uiText('Weather'), weather),
                  mkf(uiText('Track grip'), grip), mkf(uiText('Time'), hour),
                  mkf(uiText('Time multiplier'), tmult), extras);
  sessionPane.append(sessGrid);
  const driveBtn = el('button', 'primary go-btn', uiText('Drive'));
  // what the live feed said last: picking something else changes the button
  let lastJob = null;
  // a second click on the same server joins it. (Not ondblclick: the first
  // click paints the list anew, and the second lands on another row)
  let rowClick = { id: '', at: 0 };
  const twice = id => {
    const now = Date.now();
    const yes = rowClick.id === id && now - rowClick.at < 450;
    rowClick = { id, at: yes ? 0 : now };
    return yes;
  };
  /* Join the picked server in evoview instead of the game: the server's
     track loads by itself, the car is the one picked here (its exact
     mechanical preset), the evoview tab's settings and Driver name ride
     along. Online only. */
  const evoBtn = el('button', 'go-btn evo-join', uiText('Join in evoview'));
  evoBtn.title = uiText('Drive this server in evoview (ACECM\'s own viewer) instead of the game');
  evoBtn.style.display = 'none';
  const st = el('div', 'drive-status tiny dim');
  const pwField = el('label', 'f');
  pwField.style.display = 'none';
  const pwInp = el('input');
  pwInp.type = 'password';
  pwInp.placeholder = uiText('Server password');
  pwInp.value = sel.password || '';
  pwInp.oninput = () => { sel.password = pwInp.value; };
  pwField.append(el('span', null, uiText('Password')), pwInp);
  /* Free roam servers only: where evoview drops you in - the pit garage the
     server hands out, or a spot you saved in evoview with Esc > Places on
     that map. The game picks its own spawn, so this is for Join in evoview. */
  const frField = el('label', 'f');
  frField.style.display = 'none';
  const frSel = el('select');
  frSel.onchange = () => { sel.fr_place = frSel.value; };
  frField.title = uiText('Spots come from evoview\'s Esc > Places > Save spot on this map');
  frField.append(el('span', null, uiText('Start at (evoview)')), frSel);
  let frTrack = null;
  async function paintFreeRoam() {
    const s = sel.via === 'local' ? localOf() : (sel.via === 'server' ? serverOf() : null);
    const roam = !!s && (sel.via === 'local'
      ? String(s.game_mode || '').toUpperCase() === 'FREEROAM' : !!s.free_roam);
    frField.style.display = roam && evoBtn.style.display !== 'none' ? '' : 'none';
    if (!roam) return;
    const track = String(s.track || 'eifel').toLowerCase();
    if (frTrack === track) return;
    frTrack = track;
    let names = [];
    try { names = ((await api('evoview/places?track=' + encodeURIComponent(track))) || {}).places || []; } catch (e) { /* none saved */ }
    frSel.innerHTML = '';
    const opt = (v, lab) => { const o = el('option', null, esc(lab)); o.value = v; frSel.append(o); };
    opt('', uiText('Pit garage (the server\'s)'));
    names.forEach(n => opt(n, '★ ' + n));
    if (!names.length) {
      const o = el('option', null, uiText('No saved spots yet - Esc > Places in evoview'));
      o.disabled = true;
      frSel.append(o);
    }
    frSel.value = names.includes(sel.fr_place) ? sel.fr_place : '';
    sel.fr_place = frSel.value;
  }
  const SP_HINT = uiText("Starts the session and opens the pit menu, where you can change the setup. An open game goes on from where it is.");
  const hint = el('div', 'tiny dim',
    SP_HINT);
  // the step checklist sits right under the button it reports on
  const stepsBox = el('div', 'jobsteps');
  stepsBox.hidden = true;
  sessionPane.append(pwField, frField, driveBtn, evoBtn, stepsBox, st, hint);

  /* ---- Online: ONE panel, laid out like any server browser -------------
     Tabs and tools across the top, the list filling the middle, and what
     you are about to commit to - server, car, Join - in a bar along the
     bottom. It used to be five separate cards (car, selected server,
     Session/Assists, filters, list) and the list itself got one row.
     ⚠ It BORROWS the nodes Single player uses (search, list, filters, the
     two picks, Join, the checklist) instead of building its own, so every
     paint function keeps writing into the same elements whichever layout
     shows them. borrow()/giveBack() leave a marker so each goes home. */
  const onl = el('div', 'card onl');
  onl.style.display = 'none';
  const onlBar = el('div', 'onl-bar');
  const onlTabs = el('div', 'onl-tabs');
  const onlTools = el('div', 'onl-tools');
  const slotSearch = el('div', 'onl-search');
  const slotDirect = el('div', 'onl-direct');
  const filtBtn = el('button', 'sm', uiText('Filters'));
  filtBtn.onclick = () => {
    onl.classList.toggle('filters-open');
    filtBtn.classList.toggle('on', onl.classList.contains('filters-open'));
  };
  const refreshBtn = el('button', 'sm', uiText('Refresh'));
  refreshBtn.title = uiText("Ask the lobby for the public list (a few seconds). If that cannot work, launches the game and reads it from Multiplayer");
  refreshBtn.onclick = async () => {
    const r = await api('drive/capture', {});
    if (!r.ok) { toast(r.error || uiText('Could not start'), true); return; }
    liveKick();
  };
  // ⚠ onDrive() disables this while a job runs - through the outer binding
  pullBtn = refreshBtn;
  const manageBtn = el('button', 'sm', uiText('Manage servers'));
  manageBtn.onclick = () => go('servers');
  const ipBtn = el('button', 'sm', uiText('+ Add by IP'));
  ipBtn.title = uiText('Join or save a server by its address');
  ipBtn.onclick = e => {
    e.stopPropagation();
    const open = !onl.classList.contains('direct-open');
    onl.classList.toggle('direct-open', open);
    ipBtn.classList.toggle('on', open);
    if (open) { const i = slotDirect.querySelector('input'); if (i) i.focus(); }
  };
  slotDirect.onclick = e => e.stopPropagation();
  // one document listener for the life of the app; it closes whichever
  // panel is current (a rebuild replaces drivePage._closeIp)
  drivePage._closeIp = () => {
    onl.classList.remove('direct-open');
    ipBtn.classList.remove('primary');
  };
  if (!drivePage._ipBound) {
    drivePage._ipBound = true;
    document.addEventListener('click', () => drivePage._closeIp && drivePage._closeIp());
  }
  const ipWrap = el('div', 'onl-ipwrap');
  ipWrap.append(ipBtn, slotDirect);
  onlTools.append(slotSearch, filtBtn, refreshBtn, manageBtn, ipWrap);
  onlBar.append(onlTabs, onlTools);
  const onlBody = el('div', 'onl-body');
  /* Free roam alone: what the game's own free roam page offers. */
  const roamOpts = el('div', 'roam-opts');
  roamOpts.style.display = 'none';
  {
    const pickOne = (label, key, choices, num) => {
      const s = el('select');
      choices.forEach(([v, lab]) => {
        const o = el('option', null, esc(lab));
        o.value = String(v);
        if (String(v) === String(sel[key])) o.selected = true;
        s.append(o);
      });
      s.onchange = () => { sel[key] = num ? Number(s.value) : s.value; };
      const l = el('label', 'f');
      l.append(el('span', null, label), s);
      roamOpts.append(l);
    };
    pickOne(uiText('Time'), 'tod_hour', Array.from({ length: 24 }, (_, h) => [h, String(h).padStart(2, '0') + ':00']), true);
    pickOne(uiText('Clock speed'), 'time_mult', [1, 2, 4, 6, 12, 24, 48].map(v => [v, v + '×']), true);
    pickOne(uiText('Weather'), 'weather', (d.weather || ['CLEAR']).map(w => [w, enumLabel(w)]));
    pickOne(uiText('Traffic'), 'fr_traffic', [['Off', uiText('Off')], ['Low', uiText('Low')], ['Medium', uiText('Medium')], ['High', uiText('High')]]);
    pickOne(uiText('Traffic mix'), 'fr_traffic_mode', [['Standard', uiText('Standard')], ['Realistic', uiText('By time of day')]]);
    pickOne(uiText('Experience'), 'fr_experience', [['Easy', uiText('Easy')], ['Realistic', uiText('Realistic')]]);
    const cl = el('label', 'ctl');
    const cb = el('input');
    cb.type = 'checkbox';
    cb.checked = sel.fr_collisions;
    cb.onchange = () => { sel.fr_collisions = cb.checked; };
    cl.append(cb, el('span', null, uiText('Traffic can hit you')));
    roamOpts.append(cl);
  }
  /* The map: Eifel, or one of your own. Shown only when there is one. */
  const roamMaps = d.fr_maps || [];
  if (sel.fr_map && !roamMaps.some(m => m.name === sel.fr_map)) sel.fr_map = '';
  const roamMap = el('label', 'f roam-map');
  const roamNote = el('div', 'tiny dim roam-note');
  let roamInfo = { map: '', spawns: d.fr_places || [], traffic: true };
  {
    const s = el('select');
    [['', 'Eifel']].concat(roamMaps.map(m => [m.name, m.name])).forEach(([v, lab]) => {
      const o = el('option', null, esc(lab));
      o.value = v;
      if (v === sel.fr_map) o.selected = true;
      s.append(o);
    });
    s.onchange = () => { sel.fr_map = s.value; sel.fr_start = ''; paintAlone(); paintSelected(); };
    roamMap.append(el('span', null, uiText('Map')), s);
    roamMap.hidden = !roamMaps.length;
    roamOpts.prepend(roamMap);
  }
  onlBody.append(roamOpts, roamNote);
  const onlFoot = el('div', 'onl-foot');
  const footSel = el('div', 'onl-sel');
  const footCar = el('div', 'onl-car');
  const footGo = el('div', 'onl-go');
  const favBtn = el('button', 'onl-fav', '☆');
  function favOfSel() {
    return favs.find(f => f.ip === sel.server_ip
      && Number(f.tcp) === Number(sel.server_tcp_port));
  }
  function paintFavBtn() {
    const on = !!favOfSel();
    favBtn.textContent = on ? '★' : '☆';
    favBtn.classList.toggle('on', on);
    favBtn.title = on ? uiText('Remove from Favourites') : uiText('Save to Favourites');
    favBtn.style.display = sel.via === 'server' && sel.server_ip ? '' : 'none';
  }
  favBtn.onclick = async () => {
    const f = favOfSel();
    const r = f ? await api('drive/fav/remove', { id: f.id })
      : await api('drive/fav/add',
                  { target: `${sel.server_ip}:${sel.server_tcp_port}` });
    if (!r || r.ok === false) { toast((r && r.error) || uiText('could not save'), true); return; }
    favs = r.favourites || [];
    toast(f ? uiText('Removed from Favourites') : uiText('Saved to Favourites'));
    paintOnlTabs();
    if (sel.favTab) paintServers();
  };
  const assistBtn = el('button', '', uiText('Assists'));
  assistBtn.title = uiText('Driving assists - saved to your game profile');
  assistBtn.onclick = () => openAssists();
  onlFoot.append(footSel, footCar, footGo);
  onl.append(onlBar, onlBody, onlFoot);
  p.append(onl);

  const homes = new Map();
  function borrow(node, into) {
    if (!homes.has(node) && node.parentNode) {
      const m = document.createComment('home');
      node.parentNode.insertBefore(m, node);
      homes.set(node, m);
    }
    if (node.parentNode !== into) into.append(node);
  }
  function giveBack(node) {
    const m = homes.get(node);
    if (m && m.parentNode && node.nextSibling !== m)
      m.parentNode.insertBefore(node, m);
  }

  function paintOnlTabs() {
    onlTabs.innerHTML = '';
    const tab = sel.via === 'roam' ? 'alone' : sel.via === 'local' ? 'mine'
      : (sel.favTab ? 'favs' : 'public');
    (sel.roam
      ? [['public', uiText('Servers'), (d.servers || []).filter(s => s.free_roam).length],
         ['alone', uiText('Drive alone'), 0],
         ['mine', uiText('My servers'), (d.local_servers || []).filter(isRoamServer).length]]
      : [['public', uiText('Public'), (d.servers || []).length],
         ['favs', uiText('Favourites'), favs.length],
         ['mine', uiText('My servers'), (d.local_servers || []).length]]).forEach(([k, lab, n]) => {
      const b = el('button', k === tab ? 'on' : '');
      b.append(document.createTextNode(lab));
      if (n) b.append(el('span', 'n', String(n)));
      b.onclick = () => {
        sel.favTab = k === 'favs';
        if (sel.favTab && !favsLoaded) loadFavs();
        setVia(k === 'mine' ? 'local' : k === 'alone' ? 'roam' : 'server');
        paintTracks();
      };
      onlTabs.append(b);
    });
    if (!favsLoaded) loadFavs();
    const pub = tab === 'public';
    filtBtn.style.display = pub ? '' : 'none';
    refreshBtn.style.display = pub ? '' : 'none';
    manageBtn.style.display = tab === 'mine' ? '' : 'none';
    ipWrap.style.display = tab === 'mine' || tab === 'alone' ? 'none' : '';
    roamOpts.style.display = tab === 'alone' ? '' : 'none';
    if (tab !== 'alone') roamNote.style.display = 'none';
    paintFavBtn();
    if (!pub) {
      onl.classList.remove('filters-open');
      filtBtn.classList.remove('primary');
    }
  }
  _onlReady = true;

  function openAssists() {
    const veil = el('div', 'pk-veil');
    const box = el('div', 'pk-box');
    const head = el('div', 'pk-head');
    const x = el('button', 'pk-x', '×');
    head.append(el('h3', null, uiText('Assists')), x);
    const body = el('div', 'pk-body pk-pad');
    const was = assistPane.style.display;
    borrow(assistPane, body);
    assistPane.style.display = '';
    box.append(head, body);
    veil.append(box);
    document.body.append(veil);
    const close = () => {
      giveBack(assistPane);
      assistPane.style.display = was;
      veil.remove();
    };
    x.onclick = close;
    veil.onclick = e => { if (e.target === veil) close(); };
  }

  function layoutOnline(on) {
    wrap.style.display = on ? 'none' : '';
    onl.style.display = on ? '' : 'none';
    const parts = [[trkSearch, slotSearch], [directBox, slotDirect],
                   [srvBox, onlBody], [stepsBox, onlBody],
                   [trkHead, footSel], [favBtn, footSel], [carHead, footCar],
                   [pwField, footGo], [frField, footGo], [assistBtn, footGo], [driveBtn, footGo], [evoBtn, footGo],
                   [st, onlFoot]];
    evoBtn.style.display = on && sel.via !== 'roam' ? '' : 'none';
    if (on) {
      parts.forEach(([n, into]) => borrow(n, into));
      hint.style.display = 'none';
      paintOnlTabs();
    } else {
      parts.forEach(([n]) => giveBack(n));
      hint.style.display = '';
    }
  }
  // ⚠ computed BEFORE the assists block is added: it selects direct-child
  // label.f, and the assists fields live one level down so they cannot be
  // caught by the single-player show/hide.
  const spFields = sessionPane.querySelectorAll(':scope > .sess-grid > label.f');

  /* ---- assists ----------------------------------------------------------
     The game stores these in the profile (Saved Games\ACE\AssistSettings), so
     writing them is exactly what the in-game Assists page does: no patching,
     nothing in content.kspkg, and joining a server is unaffected because the
     server hashes CAR CONTENT, not the profile.
     ⚠ Damage is shown as a percentage because that is what the game shows;
     it is stored offset by one (0% == -1.0). assists.py does the conversion. */
  const asBadge = el('div', 'tiny dim assists-note');
  const asBody = el('div', 'assists-body');
  assistPane.append(asBadge, asBody);

  const penBox = el('div', 'sp-pen');
  assistPane.append(penBox);

  async function loadSpPenalties() {
    penBox.innerHTML = '';
    let pens = null;
    try {
      pens = await api('penalties');
    } catch (e) { return; }
    const info = pens && pens.client;
    if (!info) return;
    const isOff = info.state === 'off';
    const isOn = info.state === 'on';
    const head = el('div', 'sp-pen-head');
    head.innerHTML = `<b>${esc(uiText('Single player penalties'))}</b>`
      + `<span class="tiny dim">${esc(uiText('currently {0}', isOff ? uiText('OFF') : isOn ? uiText('ON') : String(info.state)))}</span>`;
    penBox.append(head);
    penBox.append(el('div', 'tiny dim',
      uiText("Cutting, speeding in the pits and so on, for your own offline sessions. This edits the game’s own content, so a Kunos update resets it.")));
    if (isOff || isOn) {
      const b = el('button', 'sm' + (isOn ? ' danger' : ''),
                   isOn ? uiText('Turn penalties off') : uiText('Turn penalties on'));
      b.onclick = async () => {
        b.disabled = true;
        const r = await api('penalties/set', { side: 'client', off: isOn });
        b.disabled = false;
        toast(r.ok ? uiText("Single player penalties {0}", (r.state || '').toUpperCase())
                   : (r.error || uiText('Failed')), !r.ok);
        loadSpPenalties();
      };
      penBox.append(b);
    }
    matchPaneHeights();
  }

  const wallBox = el('div', 'sp-pen');
  assistPane.append(wallBox);

  /* Eifel free roam's invisible walls (map edge, GP ring, road blocks). The
     game's own collision, so a client-side archive edit, like penalties. */
  async function loadFreeroamWalls() {
    wallBox.innerHTML = '';
    let w = null;
    try { w = await api('freeroamwalls'); } catch (e) { return; }
    if (!w || !w.ok || !w.walls) return;
    const head = el('div', 'sp-pen-head');
    const label = w.state === 'off' ? uiText('removed') : w.state === 'on' ? uiText('in place')
      : uiText("{0} of {1} removed", w.removed, w.walls);
    head.innerHTML = `<b>${esc(uiText('Free roam walls'))}</b>`
      + `<span class="tiny dim">${esc(uiText('currently {0}', label))}</span>`;
    wallBox.append(head);
    wallBox.append(el('div', 'tiny dim',
      uiText("The invisible walls that keep you inside the Eifel free roam map and off closed roads. Removing them lets you drive past the edge, where the map may simply end. A Kunos update puts them back.")));
    const removing = w.state !== 'off';
    const b = el('button', 'sm' + (removing ? ' danger' : ''),
                 removing ? uiText('Remove walls') : uiText('Put walls back'));
    b.onclick = async () => {
      b.disabled = true;
      const r = await api('freeroamwalls/set', { on: !removing });
      b.disabled = false;
      toast(r.ok ? (removing ? uiText('Free roam walls removed') : uiText('Free roam walls back in place'))
                 : (r.error || uiText('Failed')), !r.ok);
      loadFreeroamWalls();
    };
    wallBox.append(b);
    matchPaneHeights();
  }

  async function loadAssists() {
    const r = await api('assists');
    asBody.innerHTML = '';
    if (!r || !r.ok) {
      asBadge.textContent = '';
      asBody.append(el('div', 'tiny dim', (r && r.error) || uiText('unavailable')));
      return;
    }
    asBadge.textContent = uiText("Applies to the game itself, not to a session - these are the same settings as the in-game Assists page.");
    const pending = {};
    const grid = el('div', 'assists-grid');
    function mkNum(key, label, val) {
      const l = el('label', 'f');
      const i = el('input');
      i.type = 'number'; i.min = '0'; i.max = '100'; i.value = val;
      i.onchange = () => { pending[key] = i.value; };
      l.append(el('span', null, label), i);
      return l;
    }
    grid.append(mkNum('damage_pct', uiText('Damage %'), r.damage_pct),
                mkNum('stability_control', uiText('Stability %'), r.stability_control));
    (r.toggles || []).forEach(t => {
      const l = el('label', 'f');
      const s = el('select');
      /* ⚠ Off/On only. RacingSetting has a third value, FREE (2), and it is
         the game's own name - but it belongs to the FIXED presets
         (Beginner/Rookie/Expert/Pro), where it means "this preset does not
         dictate this assist, use the driver's own". ACECM only ever writes
         the CUSTOM preset, which IS the driver's own setting, so offering
         Free here asked a question with no meaning. It is still shown if the
         file already holds it, rather than silently rewriting a value we did
         not put there. */
      const opts = [['off', uiText('Off')], ['on', uiText('On')]];
      if (t.value === 'free') opts.push(['free', uiText('Free (from a preset)')]);
      opts.forEach(([v, lab]) => {
        const o = el('option', null, lab);
        o.value = v;
        if (v === t.value) o.selected = true;
        s.append(o);
      });
      s.onchange = () => { pending[t.name] = s.value; };
      l.append(el('span', null, esc(uiText(t.label))), s);
      grid.append(l);
    });
    const save = el('button', 'sm primary', uiText('Save assists'));
    save.onclick = async () => {
      if (!Object.keys(pending).length) { toast(uiText('Nothing changed')); return; }
      save.disabled = true;
      const res = await api('assists', pending);
      save.disabled = false;
      if (!res || !res.ok) { toast((res && res.error) || uiText('Could not save'), true); return; }
      toast(uiText('Assists saved'));
      loadAssists();
    };
    asBody.append(grid, save);
    /* ⚠ Single-player penalties belong HERE, not on the Servers page. They
       are a property of your own client - "affects only your own
       singleplayer" - so sitting beside the dedicated-server switch made them
       read as a server setting. The server half stays on Servers, where it
       does belong. Appended last: it is a separate concern from the assists
       above it, and it writes to content.kspkg rather than the profile. */
    loadSpPenalties();
    loadFreeroamWalls();
    matchPaneHeights();
  }

  /* ⚠ Both panes claim the same height, so switching Session <-> Assists does
     not resize the card under them - that jump is what made the UI feel like
     it morphed. Measured rather than a magic number in the CSS: the panes are
     different heights on different windows, and a guessed value is wrong on
     every window except the one it was guessed on. */
  /* ⚠ The grid's height is measured, never assumed. What sits above it is
     not a constant: the header can carry an attention banner, and the mode
     bar wraps to a second row in a narrow window - so every hard-coded
     subtraction was right at one size and wrong at the next, which is what
     made the page overflow on first open and while resizing. */
  function fitDrive() {
    // ⚠ _wanted too: _page is only set AFTER the page finishes building, so
    // every fit during the build bailed out here and the grid ran on the
    // calc() fallback - the page was never actually fitted except on resize
    if ((_page !== 'drive' && _wanted !== 'drive') || !wrap.isConnected) return;
    const top = (wrap.style.display === 'none' ? onl : wrap)
      .getBoundingClientRect().top;
    // the .page bottom padding is the only thing below the grid
    const pad = parseFloat(getComputedStyle(p).paddingBottom) || 0;
    const h = Math.max(340, Math.round(innerHeight - top - pad));
    document.documentElement.style.setProperty('--drive-h', h + 'px');
  }
  // ⚠ Re-fit whenever anything ABOVE the grid changes size, not just the
  // window: the activity strip and the attention banner come and go on
  // their own, and a stale fit left the page scrolling by their height.
  // One observer per build, replacing the last - the old
  // addEventListener('resize') here added another listener every rebuild.
  if (drivePage._ro) drivePage._ro.disconnect();
  if (typeof ResizeObserver === 'function') {
    const ro = new ResizeObserver(() => fitDrive());
    ['header', '#activity', '#attention'].forEach(q => { const n = $(q); if (n) ro.observe(n); });
    ro.observe(viaBar);
    drivePage._ro = ro;
  }
  if (!drivePage._onResize) {
    drivePage._onResize = true;
    addEventListener('resize', () => drivePage._fit && drivePage._fit());
  }
  drivePage._fit = fitDrive;
  requestAnimationFrame(fitDrive);

  function matchPaneHeights() {
    sessionPane.style.minHeight = '';
    assistPane.style.minHeight = '';
    const hidden = assistPane.style.display === 'none';
    if (hidden) { assistPane.style.visibility = 'hidden'; assistPane.style.display = ''; }
    const h = Math.max(sessionPane.offsetHeight, assistPane.offsetHeight);
    if (hidden) { assistPane.style.display = 'none'; assistPane.style.visibility = ''; }
    if (h > 0) {
      sessionPane.style.minHeight = h + 'px';
      assistPane.style.minHeight = h + 'px';
    }
  }
  loadAssists();

  function numInp(key, min, max) {
    const n = el('input');
    n.type = 'number';
    n.min = String(min);
    n.max = String(max);
    n.value = String(sel[key]);
    n.oninput = () => {
      const v = Number(n.value);
      if (!Number.isNaN(v)) sel[key] = v;
    };
    return n;
  }
  function editGrid() {
    openGrid({ cars: d.cars || [], grid: sel.grid, shuffle: sel.grid_shuffle, fill: sel.num_opponents,
      done: (grid, shuffle) => {
        sel.grid = grid;
        sel.grid_shuffle = shuffle;
        if (grid.length) sel.num_opponents = gridTotal(grid);
        paintExtras();
      } });
  }
  function paintExtras() {
    extras.innerHTML = '';
    const m = sel.game_mode;
    /* ⚠ The game's RACE TYPE toggle. A race is LAPS or TIME and the duration
       box has to follow it - we used to write LAPS unconditionally, so a
       timed race could not be set up here at all. */
    const raceBits = () => {
      const t = el('select');
      [['LAPS', uiText('Laps')], ['TIME', uiText('Time')]].forEach(([v, lab]) => {
        const o = el('option', null, lab);
        o.value = v;
        if (v === sel.race_type) o.selected = true;
        t.append(o);
      });
      t.onchange = () => { sel.race_type = t.value; paintExtras(); };
      return [mkf(uiText('Race type'), t),
              sel.race_type === 'TIME'
                ? mkf(uiText('Race (minutes)'), numInp('race_minutes', 1, 600))
                : mkf(uiText('Race (laps)'), numInp('race_laps', 1, 200))];
    };
    const span = (label, node) => {
      const l = mkf(label, node);
      l.classList.add('span2');
      return l;
    };
    if (m === 'PRACTICE' || m === 'HOTLAP' || m === 'HOTSTINT' || m === 'TEST_DRIVE') {
      extras.append(span(uiText('Duration (minutes)'), numInp('duration_min', 1, 600)));
    }
    if (aiModes.includes(m)) {
      extras.append(
        // the game's slider is min=1 max=32
        sel.grid_mode === 'custom'
          ? mkf(uiText('AI cars'), (() => {
            const b = el('button', 'grid-sum', esc(gridWords(sel.grid)));
            b.type = 'button';
            b.title = uiText('Choose the cars');
            b.onclick = editGrid;
            return b;
          })())
          : mkf(uiText('AI cars'), numInp('num_opponents', 1, 32)),
        mkf(uiText('Opponents drive'), (() => {
          const c = el('select');
          [['same', uiText('The same car as you')], ['auto', uiText('Cars of a similar level')], ['custom', uiText('Your own grid')]].forEach(([v, lab]) => {
            const o = el('option', null, lab);
            o.value = v;
            if (sel.grid_mode === v) o.selected = true;
            c.append(o);
          });
          c.onchange = () => {
            sel.grid_mode = c.value;
            paintExtras();
            if (c.value === 'custom' && !sel.grid.length) editGrid();
          };
          return c;
        })()),
        // ⚠ the game's skill slider starts at 80, not 0 - anything lower has
        // no position on it
        mkf(uiText('AI skill min'), numInp('skill_min', 80, 100)),
        mkf(uiText('AI skill max'), numInp('skill_max', 80, 100)),
      );
      const agg = el('select');
      (d.aggressiveness || ['Safe', 'Normal', 'Competitive']).forEach(a => {
        const o = el('option', null, uiText(a));
        o.value = a;
        if (a === sel.aggressiveness) o.selected = true;
        agg.append(o);
      });
      agg.onchange = () => { sel.aggressiveness = agg.value; };
      extras.append(span(uiText('AI behaviour'), agg));
    }
    if (m === 'RACE_WEEKEND') {
      extras.append(
        mkf(uiText('Practice (min)'), numInp('practice_min', 1, 240)),
        mkf(uiText('Qualifying (min)'), numInp('quali_min', 1, 120)),
        mkf(uiText('Warmup (min)'), numInp('warmup_min', 0, 60)),
        ...raceBits(),
      );
    }
    if (m === 'INSTANT_RACE') {
      extras.append(
        ...raceBits(),
        mkf(uiText('Grid position (0=auto)'), numInp('starting_position', 0, 40)),
      );
    }
  }

  /* The chosen car/track as a card that opens its picker.

     ⚠ `open` is re-bound on EVERY paint. paintHead runs again whenever the
     selection changes, so a handler attached once outside would be dropped
     along with the innerHTML it was attached to - the card would open the
     picker until you picked something, and then never again. */
  function paintHead(box, imgSrc, title, sub, open, row) {
    box.innerHTML = '';
    const has = !!imgSrc && !/[?&](id|folder)=(&|$)/.test(imgSrc);
    box.classList.toggle('row-pick', !!row);
    box.classList.toggle('empty-pick', !has && !row);
    if (has) {
      const img = el('img');
      img.alt = '';
      img.src = imgSrc;
      // a car with no render must not leave a broken-image glyph on the card
      img.onerror = () => {
        img.remove();
        if (!row) box.classList.add('empty-pick');
      };
      box.append(img);
    }
    const bar = el('div', 'dp-bar');
    const t = el('div', 'grow');
    t.innerHTML = `<b>${esc(title || uiText('Nothing selected'))}</b>`
      + (sub ? `<div class="dp-sub">${esc(sub)}</div>` : '');
    bar.append(t);
    if (open) bar.append(el('span', 'dp-kebab', '⋮'));
    box.append(bar);
    box.onclick = open || null;
    box.title = open ? uiText('Click to choose') : '';
  }

  /* One picker, used by both columns. It does NOT rebuild the list: it moves
     the existing search box and list into a dialog and puts them back on
     close. That keeps every behaviour they already have - the variant
     grouping, the server's allowed-cars filter, the incremental repaint -
     instead of a second implementation that would drift from the first. */
  function openPicker(title, search, list, extra, wide) {
    const veil = el('div', 'pk-veil');
    const box = el('div', 'pk-box' + (wide ? ' pk-wide' : ''));
    const head = el('div', 'pk-head');
    const h = el('h3', null, title);
    const x = el('button', 'pk-x', '×');
    const body = el('div', 'pk-body');

    const home = list.parentNode;
    const mark = document.createComment('picker');
    home.insertBefore(mark, search);

    // they sit hidden in the column between openings; the dialog is the only
    // place they are meant to be seen
    const wasSearch = search.style.display, wasList = list.style.display;
    const wasExtra = extra ? extra.style.display : null;
    search.style.display = '';
    list.style.display = '';
    if (extra) extra.style.display = '';
    head.append(h, search, x);
    if (extra) body.append(extra);
    body.append(list);
    box.append(head, body);
    veil.append(box);
    document.body.append(veil);
    search.focus();

    const close = () => {
      // ⚠ put them back where they were, in order, or the next open finds
      // them detached and the column is left empty.
      // ⚠ The placeholder can itself be DETACHED by the time we close: the
      // Drive poll repaints while the picker is open, and Online mode moves
      // the server box between columns, either of which takes the comment
      // node with it. Reading .parentNode blind threw here, which aborted
      // close() and left the search box and list stranded inside a dialog
      // that was already gone - the column then came back empty. Fall back
      // to the container we borrowed them from.
      const back = mark.parentNode || home;
      const at = mark.parentNode ? mark : null;
      back.insertBefore(search, at);
      if (extra) back.insertBefore(extra, at);
      back.insertBefore(list, at);
      mark.remove();
      search.style.display = wasSearch;
      list.style.display = wasList;
      // ⚠ Not the value captured when the picker OPENED - the mode may have
      // changed while it was open, and restoring the old one is how the
      // server filters ended up visible in Single player.
      if (extra === srvFilters) {
        srvFilters.style.display = sel.via === 'server' ? '' : 'none';
      } else if (extra) {
        extra.style.display = wasExtra;
      }
      veil.remove();
      document.removeEventListener('keydown', onKey);
    };
    const onKey = e => { if (e.key === 'Escape') close(); };
    document.addEventListener('keydown', onKey);
    x.onclick = close;
    veil.onclick = e => { if (e.target === veil) close(); };
    /* Picking something is the point of the dialog - shut it afterwards.

       ⚠ NOT keyed on row.dataset.id. Only the car rows set it; track and
       server rows never did, so tracks selected but the dialog stayed open
       and had to be dismissed by hand. The one row that must NOT close is a
       car's variant expander, and that is the only row with a caret in it -
       so ask about the caret rather than about an id that most rows lack.
       Buttons inside a row (List in browser) stopPropagation, so they never
       reach this. */
    list.addEventListener('click', e => {
      const row = e.target.closest && e.target.closest('.drive-row');
      if (row && !row.querySelector('.drive-caret')) setTimeout(close, 0);
    });
    return close;
  }

  function paintCars() {
    const q = (carSearch.value || '').toLowerCase();
    driveFilter.car = carSearch.value;
    const allow = allowedCars();
    const allowKey = allow ? [...allow].sort().join('|') : '*';
    if (carList.dataset.built !== '1' || carList.dataset.allow !== allowKey) {
      carList.innerHTML = '';
      carList.dataset.built = '1';
      carList.dataset.allow = allowKey;
      const pool = (d.cars || []).filter(c => !allow || carAllowed(c, allow));
      if (!pool.length) {
        carList.append(el('div', 'empty',
          allow ? uiText('No cars allowed on this server') : uiText('No cars')));
      } else {
        /* ⚠ One row per CAR, not per preset. The AE86 ships four presets
           and the Gr86 three, so a flat list repeated the same car name over
           and over and buried the rest - 116 rows for 85 actual cars. A car
           with variants expands to show them; a car with one is just a row. */
        const groups = new Map();
        pool.forEach(c => {
          const key = c.model || c.id;
          if (!groups.has(key)) groups.set(key, []);
          groups.get(key).push(c);
        });

        const mkRow = (c, variant) => {
          const r = el('div', 'drive-row' + (variant ? ' drive-variant' : '')
                              + (c.id === sel.car ? ' on' : ''));
          r.dataset.id = c.id;
          r.dataset.blob = `${c.label} ${c.id} ${c.brand || ''}`.toLowerCase();
          if (!variant) {
            const img = el('img');
            img.loading = 'lazy';
            img.alt = '';
            // ⚠ preset too: trims share a model folder, so id alone showed
            // the same picture for every trim and never your livery.
            img.src = 'api/thumb/car?small=1&id=' + encodeURIComponent(c.model || c.id)
                    + '&preset=' + encodeURIComponent(c.id) + picV();
            img.onerror = () => { img.style.visibility = 'hidden'; };
            r.append(img);
          }
          const t = el('div', 'grow');
          /* ⚠ Head rows name the CAR, variant rows name only the VARIANT.
             The base cars ship up to four mechanical presets and every one of
             them used to render as the same full label, so the list showed
             "BMW M2 Coupe" twice with nothing but "_mech_1" / "_mech_2" to
             tell them apart. The game names its own variants (Performance,
             Weissach, Kouki, 450); base_label / variant come from it. */
          const shown = variant ? (c.variant || c.label)
                                : (c.base_label || c.label);
          t.innerHTML = `<div class="name">${esc(shown)}</div>`
            + `<div class="tiny dim">${esc(c.id)}</div>`;
          r.append(t);
          if (c.mod) r.append(el('span', 'pill warn', uiText('mod')));
          r.onclick = () => { sel.car = c.id; paintCars(); paintSelected(); };
          return r;
        };

        groups.forEach(list => {
          const first = list[0];
          if (list.length === 1) {
            carList.append(mkRow(first, false));
            return;
          }
          const head = mkRow(first, false);
          // the head row selects nothing on its own - it opens the variants
          head.dataset.id = '';
          head.onclick = null;
          const count = el('span', 'drive-count', String(list.length));
          const caret = el('span', 'drive-caret', '▸');
          head.append(count, caret);
          const kids = el('div', 'drive-kids');
          list.forEach(c => kids.append(mkRow(c, true)));
          // searching must still reach a variant, so match on any of them
          head.dataset.blob = list
            .map(c => `${c.label} ${c.id} ${c.brand || ''}`).join(' ')
            .toLowerCase();
          head.onclick = () => {
            const open = kids.classList.toggle('on');
            caret.textContent = open ? '▾' : '▸';
          };
          if (list.some(c => c.id === sel.car)) kids.classList.add('on');
          carList.append(head, kids);
        });
      }
    }
    let vis = 0;
    carList.querySelectorAll('.drive-row').forEach(r => {
      const show = !q || (r.dataset.blob || '').includes(q);
      r.style.display = show ? '' : 'none';
      r.classList.toggle('on', r.dataset.id === sel.car);
      if (show) vis++;
    });
    let empty = carList.querySelector('.empty');
    if (!vis && !empty) {
      empty = el('div', 'empty', q ? uiText('No matching cars') : uiText('No cars'));
      carList.append(empty);
    } else if (empty && vis) {
      empty.remove();
    } else if (empty && !vis && q) {
      empty.textContent = uiText('No matching cars');
    }
  }

  function ownTrack(s) {
    const map = (driveLocal && driveLocal.track_map) || {};
    const name = String(s.track || '').trim();
    return !name || !!map[name];
  }
  function ownCarOn(s) {
    const ids = new Set((driveLocal && driveLocal.car_ids) || []);
    const cars = s.cars || [];
    if (!cars.length) return true;
    return cars.some(id => {
      if (ids.has(id)) return true;
      const c = carOf(id);
      return !!(c && ((c.model && ids.has(c.model)) || ids.has(c.id)));
    });
  }
  function isAcecm(s) {
    const ip = s.server_ip || '';
    if (brTags[ip] && brTags[ip].hosted) return true;
    return /\[ACECM\]/i.test(String(s.name || ''));
  }
  /* A server the EvoForge directory told us about. Unlike isAcecm this is
     not guesswork from the name: drive sets source='evoforge' on the row when
     the directory matched it by address, and only those rows carry share_url
     - the operator's own http share for the modded track they run. */
  function isDirectoryServer(s) {
    return String(s.source || '') === 'evoforge';
  }
  function tagDriveIps(rows) {
    const ips = [...new Set(rows.map(s => s.server_ip).filter(Boolean))];
    const need = ips.filter(ip => !brTags[ip]);
    if (!need.length) return;
    need.slice(0, 72).forEach(ip => { brTags[ip] = { pending: true }; });
    (async () => {
      const batch = need.slice(0, 72);
      for (let i = 0; i < batch.length; i += 24) {
        const chunk = batch.slice(i, i + 24);
        try {
          const qs = chunk.map(ip => 'ip=' + encodeURIComponent(ip)).join('&');
          const r = await fetch('/api/browser/tag?' + qs).then(x => x.json());
          Object.assign(brTags, (r && r.hosts) || {});
        } catch (e) {}
        if (sel.via === 'server') paintServers();
        if (sel.via === 'local') paintLocal();
      }
    })();
  }

  function paintSrvFilters() {
    // shown with the server list, which is inline - only the car and the
    // single-player track use the card-and-dialog form
    srvFilters.style.display = sel.via === 'server' ? '' : 'none';
    // the Free roam tab lists free roam servers and nothing else
    if (srvFilters._mode) {
      srvFilters._mode.style.display = sel.roam ? 'none' : '';
      srvFilters._maps.style.display = sel.roam ? '' : 'none';
    }
    if (sel.via !== 'server' || srvFilters.dataset.ready) return;
    srvFilters.dataset.ready = '1';
    const sort = el('select');
    [['players', uiText('Most players')], ['ping', uiText('Lowest ping')],
     ['name', uiText('Name')], ['track', uiText('Track')]].forEach(([v, lab]) => {
      const o = el('option', null, lab);
      o.value = v;
      if (v === driveFilter.sort) o.selected = true;
      sort.append(o);
    });
    sort.onchange = () => { driveFilter.sort = sort.value; paintServers(); };
    const modeSel = srvFilters._mode = el('select');
    modeSel.style.display = sel.roam ? 'none' : '';
    modeSel.title = uiText("Free roam servers are open maps to drive around; the rest run practice, qualifying and race sessions");
    [['', uiText('All modes')], ['roam', uiText('Free roam')], ['race', uiText('Sessions')]].forEach(([v, lab]) => {
      const o = el('option', null, lab);
      o.value = v;
      if (v === (driveFilter.mode || '')) o.selected = true;
      modeSel.append(o);
    });
    modeSel.onchange = () => { driveFilter.mode = modeSel.value; paintServers(); };
    const chk = (key, lab) => {
      const l = el('label', 'ctl');
      const c = el('input');
      c.type = 'checkbox';
      c.checked = !!driveFilter[key];
      c.onchange = () => { driveFilter[key] = c.checked; paintServers(); };
      l.append(c, el('span', null, lab));
      return l;
    };
    const maps = srvFilters._maps = chk('customMap', uiText('Custom maps only'));
    maps.style.display = sel.roam ? '' : 'none';
    srvFilters.append(sort, modeSel, maps,
      chk('hideFull', uiText('Hide full')),
      chk('hideLocked', uiText('Hide password')),
      chk('hasPlayers', uiText('Has players')),
      chk('haveTrack', uiText('Track I have')),
      chk('haveCar', uiText('Car I have')),
      chk('acecmOnly', uiText('ACECM only')),
      chk('directoryOnly', uiText('External directory only')));
    if (!driveLocal) {
      api('browser/local').then(l => { driveLocal = l || {}; paintServers(); });
    }
    // The public list is fetched separately so the rest of Drive can draw
    // straight away - same late-load shape as browser/local above. Guarded
    // so the filter checkboxes repainting cannot start a second fetch.
    if (d.servers_pending && !d._srvFetch) loadServers();
  }
  function loadServers() {
    d._srvFetch = true;
    {
      api('drive/servers').then(r => {
        d._srvFetch = false;
        if (!r || r.error) {
          d.servers_pending = false;
          // ⚠ keep captured_at: without it the live feed's newer-list check
          // would fire again on every tick and refetch forever
          d.servers_meta = { error: (r && r.error) || uiText('could not load list'),
                             captured_at: (d.servers_meta || {}).captured_at };
        } else {
          expandPool(r);
          d.servers = r.servers || [];
          d.servers_meta = r.servers_meta || {};
          d.servers_pending = false;
        }
        paintOnlTabs();
        // the user may have clicked away, or switched to a different source
        if (_page !== 'drive') return;
        defaultServer();
        // (the list on screen may be another tab's by now)
        if (sel.via === 'server') { paintServers(); paintVia(); }
      });
    }
  }

  /* A server row carries the same track photo the Single player track list
     uses - the track is how you recognise a server at a glance, and a wall of
     text rows was the thing that made this list hard to read. */
  function trackThumb(track) {
    const img = el('img');
    img.loading = 'lazy';
    img.alt = '';
    img.src = 'api/thumb/track?small=1&folder=' + encodeURIComponent(track || '');
    img.onerror = () => { img.style.visibility = 'hidden'; };
    return img;
  }

  function paintServers() {
    paintSrvFilters();
    delete trkList.dataset.built;
    trkCol.querySelector('h2').textContent = uiText('Public servers');
    trkSearch.placeholder = uiText('Filter name, track, car…');
    const q = (trkSearch.value || '').toLowerCase();
    driveFilter.track = trkSearch.value;
    trkList.innerHTML = '';
    if (sel.favTab) {
      trkSearch.placeholder = uiText('Filter favourites…');
      if (!favs.length) {
        trkList.append(el('div', 'empty', favsLoaded
          ? uiText("No favourites yet. Pick a server, or type an address in Direct connect, and press ☆.")
          : uiText('Loading…')));
        if (!favsLoaded) loadFavs();
        return;
      }
      paintFavs(trkList);
      return;
    }
    const meta = d.servers_meta || {};
    if (!(d.servers || []).length) {
      // ⚠ "still coming" and "there are none" are different things to say.
      // Showing the empty-state while the fetch is in flight read as though
      // the list had failed, a moment before it appeared.
      // ⚠ el() sets innerHTML: the hint/error text comes from the lobby side
      trkList.append(el('div', 'empty', esc(
        d.servers_pending ? uiText('Loading public servers…')
        : (meta.hint || meta.error
           || uiText('No public list yet. Use Refresh list.')))));
      return;
    }
    const num = v => (typeof v === 'number' ? v : 0);
    let rows = (d.servers || []).filter(s => {
      if (driveFilter.hideFull && num(s.players) >= num(s.max_players)
          && num(s.max_players) > 0) return false;
      if (driveFilter.hideLocked && s.locked) return false;
      const kind = sel.roam ? 'roam' : driveFilter.mode;
      if (kind === 'roam' && !s.free_roam) return false;
      if (kind === 'race' && s.free_roam) return false;
      if (sel.roam && driveFilter.customMap && String(s.track || '').toLowerCase() === 'eifel') return false;
      if (driveFilter.hasPlayers && num(s.players) < 1) return false;
      if (driveFilter.haveTrack && !ownTrack(s)) return false;
      if (driveFilter.haveCar && !ownCarOn(s)) return false;
      if (driveFilter.acecmOnly && !isAcecm(s)) return false;
      if (driveFilter.directoryOnly && !isDirectoryServer(s)) return false;
      if (!q) return true;
      const blob = [s.name, s.track, s.layout, s.game_mode, s.server_ip]
        .concat(s.cars || []).join(' ').toLowerCase();
      return blob.includes(q);
    });
    rows.sort((a, b) => {
      if (driveFilter.sort === 'ping')
        return (num(a.ping) || 9999) - (num(b.ping) || 9999);
      if (driveFilter.sort === 'track')
        return String(a.track || '').localeCompare(String(b.track || ''));
      if (driveFilter.sort === 'name')
        return String(a.name || '').localeCompare(String(b.name || ''));
      return num(b.players) - num(a.players);
    });
    if (!rows.length) {
      trkList.append(el('div', 'empty',
        uiText('No matches — loosen the filters above')));
      return;
    }
    const shown = rows.slice(0, 250);
    trkList.append(srvHead(rows.length > shown.length
      ? uiText("Showing {0} of {1}", shown.length, rows.length) : uiText("{0} servers", rows.length)));
    shown.forEach(s => {
      const on = (sel.server_id && s.id === sel.server_id)
        || (sel.server_ip && s.server_ip === sel.server_ip
            && Number(s.server_tcp_port) === Number(sel.server_tcp_port));
      const r = el('div', 'drive-row srv' + (on ? ' on' : ''));
      r.dataset.ip = s.server_ip || '';
      const t = el('div', 'grow');
      const name = el('div', 'name');
      name.append(el('span', 'nm',
        esc((s.name || uiText('(unnamed)')) + (s.locked ? ' 🔒' : ''))));
      if (s.free_roam && !sel.roam) name.append(el('span', 'pill roam', uiText('Free roam')));
      if (sel.roam && String(s.track || '').toLowerCase() !== 'eifel') {
        const pill = el('span', 'pill roam', uiText('Custom map'));
        pill.title = uiText('You need this map installed to join');
        name.append(pill);
      }
      if (isAcecm(s)) {
        name.append(el('span', 'pill acecm', '<i class="dot"></i>ACECM'));
      }
      if (isDirectoryServer(s)) {
        const pill = el('span', 'pill evo', 'EvoForge');
        pill.title = s.share_url
          ? uiText('shares its content at {0}', s.share_url)
          : uiText('Listed in the external server directory');
        name.append(pill);
      }
      const sub = el('div', 'tiny dim',
        `${esc(s.track || '—')} · ${esc(s.layout || '')}`
        + (s.ping ? ` · ${s.ping}ms` : ''));
      t.append(name, sub);
      const full = num(s.max_players) > 0 && num(s.players) >= num(s.max_players);
      const pct = num(s.max_players) ? Math.min(100,
        Math.round(100 * num(s.players) / num(s.max_players))) : 0;
      const ply = el('div', 'cell ply' + (num(s.players) ? ' live' : '')
        + (full ? ' full' : ''),
        `<span><b>${s.players || 0}</b>/${s.max_players || 0}</span>`
        + `<i><u style="width:${pct}%"></u></i>`);
      const carsC = el('div', 'cell dim', esc(carsShort(s)));
      carsC.title = (s.cars || []).map(carLabel).join(', ');
      const get = el('button', 'sm', uiText('Get content'));
      get.title = s.share_url
        ? uiText('Download this track from {0}', s.share_url)
        : uiText('Ask this host\'s ACECM for anything you are missing');
      get.onclick = ev => {
        ev.stopPropagation();
        contentFrom({
          server_ip: s.server_ip,
          server_tcp_port: s.server_tcp_port,
          track: s.track || '',
          share_url: s.share_url || '',
          name: s.name || '',
        });
      };
      r.append(trackThumb(s.track), t, ply, carsC, get);
      r.title = uiText('Double click joins');
      r.onclick = () => {
        const go = twice(s.id);
        sel.server_id = s.id;
        sel.server_ip = s.server_ip;
        sel.server_tcp_port = s.server_tcp_port;
        sel.server_udp_port = s.server_udp_port;
        const allow = allowedCars();
        if (allow && sel.car && !allow.has(sel.car)) sel.car = '';
        paintServers();
        paintCars();
        paintSelected();
        paintVia();
  fitDrive();
        if (go) driveBtn.click();
      };
      trkList.append(r);
    });
    tagDriveIps(shown);
  }

  /* Column titles; Server and Players sort, like any server browser. */
  function srvHead(count) {
    const h = el('div', 'drive-row srv srv-head');
    const col = (lab, key) => {
      const c = el('div', 'cell' + (key ? ' sort' : '')
        + (key && driveFilter.sort === key ? ' on' : ''), lab);
      if (key) c.onclick = () => { driveFilter.sort = key; paintServers(); };
      return c;
    };
    h.append(el('div', 'cell dim', ''), col(uiText('Server · {0}', count), 'name'),
             col(uiText('Players'), 'players'), col(uiText('Cars')), el('div', 'cell', ''));
    return h;
  }

  const isRoamServer = s => String(s.game_mode || '').toUpperCase().endsWith('FREEROAM');

  /* The start places of the map picked: asked for once each time it changes. */
  async function loadRoamMap() {
    const map = sel.fr_map;
    roamInfo = { map, loading: true, spawns: [], traffic: true };
    let m;
    try { m = await api('freeroam/map?track=' + encodeURIComponent(map)); } catch (e) { m = null; }
    if (sel.fr_map !== map) return;
    roamInfo = Object.assign({ spawns: [], traffic: true }, m || { error: uiText('Could not read this map') }, { map });
    if (sel.via === 'roam') { paintAlone(); paintSelected(); }
  }

  /* Free roam alone: pick where you start, the map's own places. */
  function paintAlone() {
    srvFilters.style.display = 'none';
    delete trkList.dataset.built;
    const q = (trkSearch.value || '').toLowerCase();
    const own = sel.fr_map;
    if (own && roamInfo.map !== own) loadRoamMap();
    const places = own ? roamInfo.spawns : (d.fr_places || []);
    const need = own ? d.fr_maps_need : '';
    roamNote.textContent = need || (own && !roamInfo.loading && !roamInfo.traffic
      ? uiText('This map has no roads for traffic, so there is none.') : '');
    roamNote.classList.toggle('need', !!need);
    roamNote.style.display = roamNote.textContent ? '' : 'none';
    trkList.innerHTML = '';
    if (!places.length) {
      trkList.append(el('div', 'empty', own
        ? (roamInfo.loading ? uiText('Reading the map…') : (roamInfo.error || uiText('This map has no places to start from')))
        : uiText('No start places found. They come with the dedicated server (free, on Steam): install it, or set its folder in Settings.')));
      return;
    }
    if (!places.includes(sel.fr_start)) sel.fr_start = places[0];
    places.filter(n => n.toLowerCase().includes(q)).forEach(n => {
      const r = el('div', 'drive-row' + (n === sel.fr_start ? ' on' : ''));
      const t = el('div', 'grow');
      t.append(el('div', 'name', esc(n)), el('div', 'tiny dim', esc(own || 'Eifel')));
      r.append(trackThumb(roamFolder()), t);
      r.onclick = () => { sel.fr_start = n; paintAlone(); paintSelected(); };
      trkList.append(r);
    });
  }

  function roamFolder() {
    const m = roamMaps.find(x => x.name === sel.fr_map);
    return m ? m.folder : 'Eifel';
  }

  function newRoamServer() {
    _newServer = { game_mode: 'FREEROAM', name: 'Free roam' };
    go('servers');
  }

  function paintLocal() {
    srvFilters.style.display = 'none';
    delete trkList.dataset.built;
    trkCol.querySelector('h2').textContent = uiText('My servers');
    trkSearch.placeholder = uiText('Filter your servers…');
    const q = (trkSearch.value || '').toLowerCase();
    trkList.innerHTML = '';
    const be = d.backend || {};
    const rows = (d.local_servers || []).filter(s => {
      if (sel.roam && !isRoamServer(s)) return false;
      if (!q) return true;
      const blob = [s.name, s.track, s.layout, s.game_mode]
        .concat(s.cars || []).join(' ').toLowerCase();
      return blob.includes(q);
    });
    if (!rows.length) {
      const e = el('div', 'empty', sel.roam
        ? uiText('No free roam server yet. Host Eifel, or any map you have installed.')
        : uiText('No ACECM server profiles yet. Open Servers and create one, then come back.'));
      if (sel.roam) {
        sel.local_id = '';
        const b = el('button', 'primary', uiText('New free roam server'));
        b.style.cssText = 'display:block;margin:12px auto 0';
        b.onclick = newRoamServer;
        e.append(b);
      }
      trkList.append(e);
      return;
    }
    if (rows[0] && !rows.some(s => s.id === sel.local_id)) sel.local_id = (rows.find(s => s.running) || rows[0]).id;
    const note = el('div', 'tiny dim');
    note.style.padding = '6px 4px 10px';
    note.innerHTML = uiText("Join starts the host if it is stopped, writes the lobby row (track, cars, name), and opens Multiplayer so it shows as ")
      + '<b>[ACECM]</b>. '
      + (be.listening
        ? uiText('Lobby proxy is on.')
        : uiText('Lobby proxy starts with Join.'));
    trkList.append(note);
    rows.forEach(s => {
      const on = s.id === sel.local_id;
      const r = el('div', 'drive-row' + (on ? ' on' : ''));
      const t = el('div', 'grow');
      const name = el('div', 'name');
      name.append(document.createTextNode(s.name || uiText('(unnamed)')));
      name.append(el('span', 'pill acecm', '<i class="dot"></i>ACECM'));
      if (s.running) name.append(el('span', 'pill on', uiText('running')));
      if (s.no_lobby) name.append(el('span', 'pill warn', uiText('private')));
      const sub = el('div', 'tiny dim',
        `${esc(s.track || '—')} · ${esc(s.layout || '')}`
        + ` · :${s.tcp_port}`
        + ` · ${s.clients != null ? s.clients + '/' + (s.max_players || 0) : '—'}`
        + ` · ${esc(carsLine(s))}`);
      t.append(name, sub);
      const listB = el('button', 'sm' + (s.listed ? '' : ' primary'),
                       s.listed ? uiText('Listed') : uiText('List in browser'));
      listB.title = uiText("Write the lobby advertisement and start the proxy so this row appears in Multiplayer");
      listB.onclick = async ev => {
        ev.stopPropagation();
        const r = await api('drive/list', { id: s.id });
        toast(r.ok
          ? ((r.ad && r.ad.track)
            ? uiText("Listed \"{0}\" · {1}", r.ad.name, r.ad.track)
            : uiText('Listed in the lobby'))
          : (r.error || uiText('Could not list')), !r.ok);
        if (r.ok) drivePage();
      };
      r.append(trackThumb(s.track), t, listB);
      r.onclick = () => {
        sel.local_id = s.id;
        const allow = allowedCars();
        if (allow && sel.car && !carAllowed(carOf(sel.car) || {id: sel.car}, allow))
          sel.car = '';
        paintLocal();
        paintCars();
        paintSelected();
        paintVia();
      };
      trkList.append(r);
    });
  }

  function paintTracks() {
    if (sel.via === 'server') { paintServers(); return; }
    if (sel.via === 'local') { paintLocal(); return; }
    if (sel.via === 'roam') { paintAlone(); return; }
    srvFilters.style.display = 'none';
    trkCol.querySelector('h2').textContent = uiText('Track');
    trkSearch.placeholder = uiText('Filter tracks…');
    const q = (trkSearch.value || '').toLowerCase();
    driveFilter.track = trkSearch.value;
    if (trkList.dataset.built !== 'tracks') {
      trkList.innerHTML = '';
      trkList.dataset.built = 'tracks';
      const pool = d.tracks || [];
      if (!pool.length) {
        trkList.append(el('div', 'empty', d.tracks_error || uiText('No tracks')));
      } else {
        pool.forEach(t => {
          const r = el('div', 'drive-row');
          r.dataset.index = String(t.index);
          r.dataset.custom = t.custom_track || '';
          r.dataset.blob = `${t.label} ${t.track} ${t.layout} ${t.name}`.toLowerCase();
          const img = el('img');
          img.loading = 'lazy';
          img.alt = '';
          img.src = 'api/thumb/track?small=1&folder=' + encodeURIComponent(t.track || '');
          img.onerror = () => { img.style.visibility = 'hidden'; };
          const cap = el('div', 'grow');
          cap.innerHTML = `<div class="name">${esc(t.label || t.name)}</div>`
            + `<div class="tiny dim">#${t.index} · ${esc(t.layout || '')}</div>`;
          r.append(img, cap);
          if (t.mod) r.append(el('span', 'pill warn', uiText('mod')));
          r.onclick = () => {
            sel.track_index = t.index;
            sel.custom_track = t.custom_track || '';
            paintTracks();
            paintSelected();
          };
          trkList.append(r);
        });
      }
    }
    let vis = 0;
    trkList.querySelectorAll('.drive-row').forEach(r => {
      const show = !q || (r.dataset.blob || '').includes(q);
      r.style.display = show ? '' : 'none';
      const on = (sel.custom_track && r.dataset.custom === sel.custom_track)
        || (!sel.custom_track && Number(r.dataset.index) === sel.track_index);
      r.classList.toggle('on', on);
      if (show) vis++;
    });
    let empty = trkList.querySelector('.empty');
    if (!vis && !empty) {
      empty = el('div', 'empty', q ? uiText('No matching tracks') : (d.tracks_error || uiText('No tracks')));
      trkList.append(empty);
    } else if (empty && vis) {
      empty.remove();
    } else if (empty && !vis && q) {
      empty.textContent = uiText('No matching tracks');
    }
  }

  function paintSelected() {
    const c = carOf(sel.car);
    // ⚠ here, not on a row's onclick: the car can change through several
    // paths (row click, server filter clearing it, a restored pick) and only
    // this runs for all of them - hooking one click handler meant the picker
    // never appeared at all.
    if (paintSelected._lastCar !== sel.car) {
      paintSelected._lastCar = sel.car;
      drawLivery(sel.car);
      drawSpecs(sel.car);
    }
    /* ⚠ make=1 and a bust token, for this ONE card only. A livery change
       asks for a picture that has never been rendered, so without make=1 the
       server falls back to the plain model render and you keep looking at the
       old colour under the words "saved". The token is what gets past the
       browser's own cache, since the URL is otherwise identical. */
    paintHead(carHead,
      'api/thumb/car?make=1&id=' + encodeURIComponent((c && (c.model || c.id)) || '')
        + '&preset=' + encodeURIComponent((c && c.id) || '')
        + (thumbBust ? '&t=' + thumbBust : '') + picV(),
      c ? c.label : uiText('Pick a car'),
      c ? c.id : '',
      () => { paintCars(); openPicker(uiText('Choose a car'), carSearch, carList); });
    if (sel.via === 'server') {
      const s = serverOf();
      paintHead(trkHead,
        'api/thumb/track?folder=' + encodeURIComponent((s && s.track) || ''),
        s ? s.name : uiText('Pick a public server'),
        // ⚠ A direct address we know nothing about must not borrow the
        // shape of a real entry - "0/0 · all cars" reads as an empty server
        // that allows everything, when the truth is we have not been told.
        s ? ((s.direct && !s.track && !s.max_players)
             ? uiText("{0}:{1} · details unknown", s.server_ip, s.server_tcp_port)
             : `${s.track || ''} · ${s.players || 0}/${s.max_players || 0}`
               + ` · ${carsLine(s)}`
               + (s.locked ? uiText(' · password') : '')) : '',
        null);
      showTrackList(true);
      return;
    }
    if (sel.via === 'local') {
      const s = localOf();
      paintHead(trkHead,
        'api/thumb/track?folder=' + encodeURIComponent((s && s.track) || ''),
        s ? s.name : uiText('Pick your server'),
        s ? `${s.track || ''} · :${s.tcp_port}`
          + ` · ${carsLine(s)}`
          + (s.running ? uiText(' · running') : uiText(' · stopped'))
          + (s.no_lobby ? uiText(' · private') : '') : '',
        null);
      showTrackList(true);
      return;
    }
    if (sel.via === 'roam') {
      paintHead(trkHead, 'api/thumb/track?folder=' + encodeURIComponent(roamFolder()),
                sel.fr_start || uiText('Pick a start place'), uiText('{0} · free roam alone', sel.fr_map || 'Eifel'), null);
      showTrackList(true);
      return;
    }
    const t = pickedTrack();
    paintHead(trkHead,
      'api/thumb/track?folder=' + encodeURIComponent((t && t.track) || ''),
      t ? (t.label || t.name) : uiText('Pick a track'),
      t ? `#${t.index} · ${t.layout || ''}` : '',
      () => { paintTracks(); openPicker(uiText('Choose a track'), trkSearch, trkList); });
    showTrackList(false);
  }

  /* Servers keep the old inline list; a track uses the card + dialog.

     ⚠ Both live in the same column and the same three nodes, so whichever
     mode paints last decides what is on screen - leaving this to the picker
     alone meant switching from Public servers back to Single player left the
     server list sitting under the track card. */
  function showTrackList(inline) {
    srvBox.classList.toggle('has-list', !!inline);
    /* ⚠ The public-server filters are re-asserted HERE, on every repaint,
       not just where they are first hidden. Their visibility was set at four
       scattered points (paintTracks, paintLocal, paintSrvFilters, and
       openPicker restoring whatever it captured on open), so any path that
       repainted in a different order could leave "Most players / Hide full /
       ACECM only" sitting under the TRACK card in Single player. This runs
       for every mode on every repaint, so the rule is stated once. */
    srvFilters.style.display = sel.via === 'server' ? '' : 'none';
    trkSearch.style.display = inline ? '' : 'none';
    trkList.style.display = inline ? '' : 'none';
    trkSearch.placeholder = sel.via === 'server'
      ? uiText('Filter name, track, car…')
      : (sel.via === 'local' ? uiText('Filter your servers…')
        : (sel.via === 'roam' ? uiText('Filter places…') : uiText('Filter tracks…')));
  }

  function paintVia() {
    paintDirect();
    if (_onlReady) paintFavBtn();
    const on = sel.via !== 'sp';
    spFields.forEach(n => { n.style.display = on ? 'none' : ''; });
    extras.style.display = on ? 'none' : '';
    /* The preview card never moves - it is the left column's second tile in
       every mode. Only the list travels: online it sits above the Join
       button, in Single player it goes back under its own preview so the
       picker dialog can borrow it. */
    if (trkCol.parentNode !== leftCol) leftCol.append(trkCol);
    layoutOnline(on);
    paintFreeRoam();
    if (typeof matchPaneHeights === 'function') matchPaneHeights();
    if (sel.via === 'server') {
      const s = serverOf();
      const meta = d.servers_meta || {};
      hint.textContent = s
        ? uiText('Sets your car to one this server allows, then joins {0}:{1}.', s.server_ip, s.server_tcp_port)
        : (meta.hint || uiText("Pick a public server. Refresh list fetches the latest from the lobby in a few seconds."));
      driveBtn.textContent = uiText('Join');
      pwField.style.display = (s && s.locked) ? '' : 'none';
    } else if (sel.via === 'local') {
      const s = localOf();
      hint.textContent = s
        ? (s.running ? uiText("Joins 127.0.0.1:{0} as [ACECM] {1}. The lobby row uses this profile's track and cars.", s.tcp_port, s.name) : uiText("Starts then joins 127.0.0.1:{0} as [ACECM] {1}. The lobby row uses this profile's track and cars.", s.tcp_port, s.name))
        : uiText('Create a server on the Servers tab, then pick it here.');
      driveBtn.textContent = s && !s.running ? uiText('Start & Join') : uiText('Join');
      pwField.style.display = (s && s.locked) ? '' : 'none';
    } else if (sel.via === 'roam') {
      pwField.style.display = 'none';
      driveBtn.textContent = uiText('Drive');
    } else {
      pwField.style.display = 'none';
      hint.textContent = SP_HINT;
      driveBtn.textContent = uiText('Drive');
      paintExtras();
    }
    paintTracks();
    paintCars();
    paintSelected();
    if (lastJob) paintGo(lastJob);
  }

  let carSearchT = 0, trkSearchT = 0;
  carSearch.oninput = () => {
    clearTimeout(carSearchT);
    carSearchT = setTimeout(paintCars, 80);
  };
  trkSearch.oninput = () => {
    clearTimeout(trkSearchT);
    trkSearchT = setTimeout(paintTracks, 80);
  };
  mode.onchange = () => { sel.game_mode = mode.value; paintExtras(); };
  weather.onchange = () => { sel.weather = weather.value; };
  grip.onchange = () => { sel.grip = grip.value; };
  hour.onchange = () => { sel.tod_hour = Number(hour.value); };
  paintVia();

  function idleLabel() {
    if (sel.via === 'local')
      return (localOf() && !localOf().running) ? uiText('Start & Join') : uiText('Join');
    return sel.via === 'server' ? uiText('Join') : uiText('Drive');
  }
  async function stopJob() {
    const x = await api('drive/cancel', {});
    if (!x.ok) toast(x.error || uiText('Could not stop'), true);
    liveKick();
  }
  /* Is something else picked than what the running Drive goes to? Then the
     button takes you there instead: the one at work stops at its next step. */
  function elsewhere(r) {
    const p = r.to;
    if (!p || r.kind === 'capture' || r.stopping) return false;
    if (p.via !== sel.via || (sel.car && p.car !== sel.car)) return true;
    if (sel.via === 'server') {
      return p.server_id && sel.server_id ? p.server_id !== sel.server_id
        : p.server_ip !== sel.server_ip || Number(p.server_tcp_port) !== Number(sel.server_tcp_port);
    }
    if (sel.via === 'local') return p.local_id !== sel.local_id;
    if (sel.via === 'roam') return (p.fr_map || '') !== (sel.fr_map || '') || (p.fr_place || '') !== (sel.fr_start || '');
    return (p.custom_track || '') !== (sel.custom_track || '') || p.game_mode !== sel.game_mode
      || (!sel.custom_track && Number(p.track_index) !== Number(sel.track_index));
  }
  function paintGo(r) {
    const phase = r.phase || 'idle';
    const busy = jobBusy(r);
    const other = busy && elsewhere(r);
    driveBtn.disabled = busy && !other;
    driveBtn.textContent = other ? (sel.via === 'server' || sel.via === 'local' ? uiText('Join this instead') : uiText('Drive this instead'))
      : busy ? (JOB_STEP[phase] || r.hint || phase) + '…' : idleLabel();
  }
  /* Everything the job reports arrives through the live feed now, so there
     is no Drive timer to arm, disarm or lose (see the live feed notes). */
  function onDrive(r) {
    if (!r) return;
    const phase = r.phase || 'idle';
    const busy = jobBusy(r);
    lastJob = r;
    paintGo(r);
    if (pullBtn) pullBtn.disabled = busy;
    paintJobSteps(stepsBox, r, {
      onStop: stopJob,
      onRetry: async () => {
        if (r.kind === 'capture') {
          const x = await api('drive/capture', {});
          if (!x.ok) toast(x.error || uiText('Could not start'), true);
          liveKick();
        } else driveBtn.onclick();
      },
    });
    // the one-line status is only for "nothing running": the checklist
    // carries everything about a job
    if (busy || !stepsBox.hidden) st.textContent = '';
    else if (r.game_running) st.textContent = sel.via === 'server' || sel.via === 'local'
      ? uiText('The game is open: Join takes it there.')
      : uiText('The game is open: Drive goes on with it.');
    else st.textContent = sel.via === 'local'
      ? uiText('Pick your ACECM server and an allowed car, then Join.')
      : (sel.via === 'server'
        ? uiText('Pick a public server and an allowed car, then Join.')
        : (sel.via === 'roam' ? uiText('Pick a car and a start place, then Drive.')
          : uiText('Pick a car and track, then Drive.')));
    // (the own grid, as the game took it)
    if (phase === 'launched' && r.grid && drivePage._gridSaid !== r.started) {
      drivePage._gridSaid = r.started;
      const out = r.grid.missing || [];
      const name = m => { const c = (d.cars || []).find(c => c.model === m); return c ? c.base_label || c.label : m; };
      if (out.length) toast(uiText('Left out of the grid, the AI cannot drive them: {0}', out.map(name).join(', ')), true);
      else if (r.grid.cut) toast(uiText('This track takes fewer cars: {0} left out of the grid', r.grid.cut), true);
    }
    // a finished list capture brings new servers: rebuild once for it
    if (r.kind === 'capture' && phase === 'launched' && (r.captured || 0) > 0
        && drivePage._reloadedFor !== r.started) {
      drivePage._reloadedFor = r.started;
      setTimeout(() => { if (_page === 'drive') drivePage(); }, 500);
    }
  }

  async function joinInEvoview(replace) {
    const s = sel.via === 'local' ? localOf() : serverOf();
    if (!s) { toast(uiText('Pick a server first'), true); return; }
    const addr = sel.via === 'local' ? `127.0.0.1:${s.tcp_port}` : `${s.server_ip}:${s.server_tcp_port}`;
    const c = carOf(sel.car);
    if (!c || !c.model) { toast(uiText('Pick a car first'), true); return; }
    const allow = allowedCars();
    if (allow && !carAllowed(c, allow)) { toast(uiText('This server does not allow that car - pick one it does'), true); return; }
    // the evoview tab's saved profile: its knobs and Driver name, not changed
    // by this (the backend is told not to save it)
    const cfg = await api('config');
    const ep = Object.assign({ knobs: {} }, (cfg && cfg.evoview) || {});
    const env = (typeof evoEnv === 'function' && evoProf) ? evoEnv() : {};
    Object.assign(env, { EVOVIEW_MP: addr, EVOVIEW_MP_PRESET: c.id });
    const name = String((ep.online && ep.online.name) || (ep.knobs || {}).mp_name || '').trim();
    if (name) env.EVOVIEW_MP_NAME = name;
    // a locked server's password, as the game's join sends it
    if (s.locked && sel.password) env.EVOVIEW_MP_PASSWORD = sel.password;
    // free roam: start from a saved Places spot instead of the pit garage
    if (frField.style.display !== 'none' && sel.fr_place) env.EVOVIEW_MP_PLACE = sel.fr_place;
    // any track id will do: evoview loads the server's own track and layout
    const profile = Object.assign({}, ep, { car: c.model, track: ep.track || 'brands_hatch', layout: '', livery: '', setup: '' });
    evoBtn.disabled = true;
    const r = await api('evoview/launch', { profile, env, replace: !!replace, no_save: true });
    evoBtn.disabled = false;
    if (r && r.busy) {
      if (await ask(uiText('evoview is already running ({0}).\n\nStop it and join {1} instead?', r.error || '', s.name || addr), uiText('Restart'))) joinInEvoview(true);
      return;
    }
    if (!r || !r.ok) { toast((r && r.error) || uiText('evoview could not start'), true); return; }
    toast(uiText("Joining {0} in evoview - the server's track loads first", s.name || addr));
  }
  evoBtn.onclick = () => joinInEvoview(false);

  driveBtn.onclick = async () => {
    if (!sel.car) { toast(uiText('Pick a car first'), true); return; }
    if (sel.via === 'server' && !sel.server_ip && !sel.server_id) {
      toast(uiText('Pick a public server first'), true); return;
    }
    const via = sel.via;
    if (via === 'sp' && !sel.roam && aiModes.includes(sel.game_mode) && sel.grid_mode === 'custom' && !sel.grid.length) {
      editGrid(); return;
    }
    if (via === 'local' && !sel.local_id) {
      toast(uiText('Pick one of your ACECM servers first'), true); return;
    }
    // a map you do not have: say so before the game tries to load it
    if (via === 'server') {
      const s = serverOf();
      if (s && driveLocal && driveLocal.track_map && !ownTrack(s)
          && !await ask(uiText("This server runs \"{0}\", and no map of that name is installed here.\n\nIf you have it under another name, go on. If not, use Get content on the server first.", s.track), uiText('Join anyway'))) return;
    }
    driveBtn.disabled = true;
    driveBtn.textContent = uiText('Starting…');
    const r = await api('drive', {
      via,
      local_id: sel.local_id,
      server_id: sel.server_id,
      server_ip: sel.server_ip,
      server_tcp_port: sel.server_tcp_port,
      server_udp_port: sel.server_udp_port,
      password: sel.password,
      car: sel.car,
      track_index: sel.track_index,
      custom_track: sel.custom_track || '',
      game_mode: sel.game_mode,
      weather: sel.weather,
      grip: sel.grip,
      tod_hour: sel.tod_hour,
      num_opponents: sel.num_opponents,
      skill_min: sel.skill_min,
      skill_max: sel.skill_max,
      aggressiveness: sel.aggressiveness,
      grid_mode: sel.grid_mode,
      grid: sel.grid,
      grid_shuffle: sel.grid_shuffle,
      duration_min: sel.duration_min,
      practice_min: sel.practice_min,
      quali_min: sel.quali_min,
      warmup_min: sel.warmup_min,
      race_laps: sel.race_laps,
      race_type: sel.race_type,
      race_minutes: sel.race_minutes,
      time_mult: sel.time_mult,
      starting_position: sel.starting_position,
      fr_place: sel.fr_start,
      fr_map: sel.fr_map,
      fr_traffic: sel.fr_traffic,
      fr_traffic_mode: sel.fr_traffic_mode,
      fr_experience: sel.fr_experience,
      fr_collisions: sel.fr_collisions,
    });
    if (!r.ok) {
      driveBtn.disabled = false;
      driveBtn.textContent = sel.via === 'server' ? uiText('Join') : uiText('Drive');
      st.innerHTML = `<b style="color:var(--red)">${esc(r.error || uiText('failed'))}</b>`;
      return;
    }
    liveKick();
  };
  // a capture that finished BEFORE this page was built must not trigger
  // the rebuild-once below on first paint
  if (live.snap && live.snap.drive && drivePage._reloadedFor === undefined)
    drivePage._reloadedFor = live.snap.drive.started;
  livePage('drive', s => {
    onDrive(s.drive);
    // a newer list landed (background refresh or Refresh list): swap it in
    // without the user having to leave and come back
    const lob = s.lobby || {};
    const shown = (d.servers_meta || {}).captured_at || 0;
    if (lob.at && lob.at > shown && !d._srvFetch && !d.servers_pending) {
      d.servers_meta = { ...(d.servers_meta || {}), captured_at: lob.at };
      loadServers();
    }
  });
}
