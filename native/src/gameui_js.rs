//! The game-UI scripts, verbatim from acecm/gameui.py (generated - keep in step).

pub const BOOT: &str = r###"
(function(){
  var href = (location.href || '').toLowerCase();
  var path = '';
  try { path = ((ksUI.menuState.get() || {}).path || '').toLowerCase(); } catch (e) {}
  var car = !!(window.CurrentCar && CurrentCar.model && CurrentCar.model.name);
  var dest = '';
  try { dest = localStorage.getItem('loadingDestination') || ''; } catch (e) {}
  var cls = '';
  try { cls = String(document.body.className || ''); } catch (e) {}
  var paint = /(?:^|\s)paintshop(?:\s|$)/.test(cls) ? 'paint' : 'nopaint';
  var locked = cls.indexOf('ui-locked') >= 0 ? 'locked' : 'open';
  var page = 'other';
  if (href.indexOf('ingame.html') >= 0) page = 'ingame';
  else if (href.indexOf('singleplayer') >= 0) page = 'sp';
  else if (href.indexOf('multiplayer') >= 0) page = 'mp';
  else if (href.indexOf('menu.html') >= 0) page = car ? 'home' : 'menu-nocar';
  else if (href.indexOf('intro') >= 0) page = 'intro';
  return [page, path, car ? 'car' : 'nocar', dest, paint, locked].join('|');
})()
"###;

pub const GOTO: &str = r###"
(function(){
  if (!window.ksUI) return 'no-ksUI';
  if ((location.href||'').indexOf('singleplayer') >= 0) return 'already-sp';
  ksUI.goTo('singleplayer.html', 'singleplayer/main');
  return 'goto-sp';
})()
"###;

pub const MPH: &str = r###"
(function(){
  if (window.__acecmMph) { window.__acecmMph.on = true; return 'already'; }
  var S = window.__acecmMph = {on: true, timer: null};
  var K = 0.621371;
  function attach(){
    if (!S.on) return;
    var host = document.querySelector('.speed .value[data-bind-value]');
    if (!host) return;                                  // HUD not built yet
    var box = host.parentNode;
    if (box.querySelector('.acecm-mph')) return;         // still attached
    var mirror = host.cloneNode(false);
    mirror.className = host.className + ' acecm-mph';
    mirror.removeAttribute('data-bind-value');
    host.style.display = 'none';
    box.insertBefore(mirror, host.nextSibling);
    var unit = box.querySelector('.unit');
    if (unit) unit.textContent = 'mph';
    var paint = function(){
      var n = parseFloat((host.textContent || '').trim());
      mirror.textContent = isFinite(n) ? String(Math.round(n * K)) : '';
    };
    paint();
    new MutationObserver(paint).observe(
        host, {childList: true, characterData: true, subtree: true});
  }
  S.detach = function(){
    S.on = false;
    if (S.timer) { clearInterval(S.timer); S.timer = null; }
    var box = document.querySelector('.speed');
    if (!box) return;
    var m = box.querySelector('.acecm-mph');
    if (m) m.remove();
    var h = box.querySelector('.value[data-bind-value]');
    if (h) h.style.display = '';
    var u = box.querySelector('.unit');
    if (u) u.textContent = 'km/h';
  };
  attach();
  // Pitting, a respawn or a session restart rebuilds the HUD and takes our
  // element with it. Re-attach from INSIDE the page so the gap is half a
  // second rather than a round trip.
  //
  // A poll, deliberately, not a MutationObserver on the tree: this HUD
  // rewrites text every frame, so a subtree observer would fire constantly
  // for something that changes a handful of times per session. The early-out
  // above makes each tick two querySelectors.
  S.timer = setInterval(attach, 500);
  return 'mph-on';
})()
"###;

pub const MPH_OFF: &str = r###"
(function(){
  if (window.__acecmMph) { window.__acecmMph.detach(); return 'mph-off'; }
  var box = document.querySelector('.speed');
  if (!box) return 'no-speedo';
  var m = box.querySelector('.acecm-mph');
  if (m) m.remove();
  var host = box.querySelector('.value[data-bind-value]');
  if (host) host.style.display = '';
  var unit = box.querySelector('.unit');
  if (unit) unit.textContent = 'km/h';
  return 'mph-off';
})()
"###;

pub const BACK_TO_PIT: &str = r###"
(function(){
  if (typeof ksUI === 'undefined') return 'no-ksUI';
  try {
    ksUI.requestNoResponse('GameMode', 'BackToPit');
    return 'sent';
  } catch (e) { return 'error:' + String((e && (e.message || e)) || e); }
})()
"###;

/// ⚠ With opponents and no grid the game closes (a division by zero, 0.10.2)
/// when it finds none of the car's class and level.
pub const DROP_GRID: &str = r###"
(function(){
  var out = [];
  try {
    var cur = GAMEMODESELECTION.Current, s = cur.sessions[0];
    s.num_opponents = 0;
    var p = GAMEMODESELECTION.save(cur.mode, cur.sessions, cur.type);
    if (p && p.catch) p.catch(function(){});
    out.push('empty');
  } catch (e) { out.push('error:' + String((e && (e.message || e)) || e)); }
  try { ksUI.goTo('menu.html', 'main/main'); out.push('home'); } catch (e) {}
  return out.join(' ');
})()
"###;

pub const START: &str = r###"
(async function(){
  /* (the loading page: a start with the menu skipped) */
  var early = (location.href||'').indexOf('intro.html') >= 0;
  if (!early && (location.href||'').indexOf('singleplayer') < 0) return 'not-on-sp';
  if (document.body && document.body.classList
      && document.body.classList.contains('paintshop')) return 'paintshop';
  if (!window.GAMEMODESELECTION) return 'no-GAMEMODESELECTION';
  try {
    /* leaving the session must not come back to the loading page */
    if (!early && window.ksUI && typeof ksUI.setOriginAsReturnPage === 'function')
      ksUI.setOriginAsReturnPage();
  } catch (e) {}
  try {
    await GAMEMODESELECTION.start();
    return 'started';
  } catch (e) {
    return 'fail:' + String((e && (e.response || e.message)) || e);
  }
})()
"###;

pub const WHERE: &str = r###"
(function(){
  var href = location.href || '';
  var path = '';
  try { path = (ksUI.menuState.get() || {}).path || ''; } catch (e) {}
  return path + '|' + href;
})()
"###;

pub const GOTO_MP: &str = r###"
(function(target){
  if (!window.ksUI) return 'no-ksUI';
  if ((location.href||'').indexOf('multiplayer') >= 0) return 'already-mp';
  if (target) {
    ksUI.goTo('multiplayer.html', 'multiplayer/serverlist/' + target);
    return 'goto-mp-target';
  }
  ksUI.goTo('multiplayer.html', 'main/serverlist');
  return 'goto-mp';
})
"###;

pub const JOIN_PUBLIC: &str = r###"
(function(want){
  var key = String(want.ip) + ':' + String(want.tcp);
  if (window.__acecmJoin === key) return 'already-sent';
  var page = document.querySelector('ks-page-serverlist');
  if (!page) return 'no-page';
  if (page.classList && page.classList.contains('loading')) return 'loading';
  var list = page.ServerList || [];
  if (!list.length) return 'waiting-list';
  /* ⚠ TWO PASSES, address first. This used to test address-then-id on each
     row in turn, so an EARLIER row whose server_id happened to match won over
     the LATER row that was the exact address. Hosting several servers puts
     them all on one ip differing only by port, which is precisely when ids
     collide or go stale - and you joined the wrong one. The address is the
     only thing that actually identifies a server; the id is a fallback for
     when we have no address at all. */
  var hit = null;
  for (var i = 0; i < list.length; i++) {
    var s = list[i];
    if (String(s.server_ip) === String(want.ip)
        && String(s.server_tcp_port) === String(want.tcp)) { hit = s; break; }
  }
  if (!hit && want.id) {
    for (var j = 0; j < list.length; j++) {
      if (String(list[j].server_id) === String(want.id)) { hit = list[j]; break; }
    }
  }
  if (!hit) return 'not-in-list:' + list.length;
  if (!window.CurrentCar || !CurrentCar.model) return 'no-car';
  try { page.setSelectedServer(hit.server_id); } catch (e) {}
  if (page.txtPassword) page.txtPassword.value = want.password || '';
  page.selectedCar = CurrentCar.model;
  page.selectedCarPguid = CurrentCar.model.car_pguid;
  if (!page.selectedServerId) return 'select-fail:' + hit.server_id;
  /* ⚠ Verify the page selected what we ASKED for before pressing Join.
     setSelectedServer can leave the page on a different row (the UI shows a
     highlighted server and "No server selected" at the same time), and
     connecting then joins whatever it happens to be sitting on. Refusing is
     right: the caller retries, and joining the wrong server is worse than
     not joining. */
  if (String(page.selectedServerId) !== String(hit.server_id)) {
    return 'select-mismatch:' + page.selectedServerId + ':' + hit.server_id;
  }
  /* ⚠ The game disables #btnJoin when the CURRENT CAR is not allowed on the
     selected server - that is the real meaning of "join did nothing" when a
     server restricts its car list. We connect through connectToServer rather
     than the button, so the button is not the mechanism here, only the
     signal: read it and say so plainly instead of retrying for 50s. Checked
     after the selection is verified, because an unselected row disables it
     too. #btnSpectate is the spectate equivalent. */
  /* ⚠ The page only runs its eligibility check (SelectServer, which is
     what enables #btnJoin) when the server's ROW is drawn. Free roam
     servers are filtered out of the normal list (game_mode_type 5, Dec 2026
     build), so their row never draws and Join stays disabled with a
     perfectly good car. Run the check ourselves and go by its answer. */
  var jb = document.querySelector('#btnJoin');
  if (jb && jb.hasAttribute('disabled')) {
    var el = window.__acecmElig || {};
    var ans = el[hit.server_id];
    if (!ans && typeof page.isEligibleServer === 'function') {
      el[hit.server_id] = 'pending';
      window.__acecmElig = el;
      page.isEligibleServer(hit.server_id).then(function (r) {
        window.__acecmElig[hit.server_id] = (r && r.response) || 'none';
      }, function () { window.__acecmElig[hit.server_id] = 'none'; });
      return 'checking-car';
    }
    if (ans === 'pending') return 'checking-car';
    if (ans !== 'JoinErrorMessage_OK') {
      var cn = (window.CurrentCar && CurrentCar.model &&
                (CurrentCar.model.name || CurrentCar.model.display_name)) || '?';
      window.__acecmJoin = '';
      window.__acecmElig[hit.server_id] = '';
      return 'car-not-eligible:' + cn + (ans ? ':' + String(ans).replace('JoinErrorMessage_', '') : '');
    }
  }
  window.__acecmJoin = key;
  try {
    page.connectToServer(false);
    return 'connect:' + hit.server_id + ':' + (hit.server_tcp_port || '')
           + ':' + (hit.server_name || '');
  } catch (e) {
    window.__acecmJoin = '';
    return 'connect-fail:' + String(e && e.message || e);
  }
})
"###;

/// Free roam's minimap: load `path` where the page would load Eifel's.
pub const MINIMAP: &str = r###"
(function(path){
  if (window.__acecmChart === path) return 'already';
  var all = document.querySelectorAll('*'), el = null;
  for (var i = 0; i < all.length && !el; i++) {
    var e = all[i];
    if (e.tagName.indexOf('MAP') >= 0 && e.Map && typeof e.Map.load === 'function' && typeof e.initMap === 'function') el = e;
  }
  if (!el) return 'no-map';
  var P = Object.getPrototypeOf(el.Map);
  if (!P.__acecmLoad) P.__acecmLoad = P.load;
  P.load = function(p){ return P.__acecmLoad.call(this, !p || /eifel\.terrainchart$/.test(p) ? path : p); };
  window.__acecmChart = path;
  /* as after a resize: with the size it knows it would not load at all */
  el.lastCanvasSize = null;
  el.tileElements = [];
  el.tileMap = {};
  if (el.mapTiles) el.mapTiles.textContent = '';
  try { el.initMap(false, function(){ if (el.centerOnPlayer) el.centerOnPlayer(); }); } catch (x) { return 'fail:' + x; }
  return 'set';
})
"###;

/// Free roam alone: set the options the game keeps for it, then start. Works
/// on the menu pages and on the loading page. On a map of one's own (`w.own`)
/// the start place must be there, and is forgotten after the start (the game
/// takes these requests in turn): Eifel does not have it.
pub const OPEN_WORLD: &str = r###"
(async function(w){
  if (!window.GAMEMODESELECTION) return 'no-GAMEMODESELECTION';
  var early = (location.href||'').indexOf('intro.html') >= 0;
  try {
    var d = await GAMEMODESELECTION.getFreeroamOptions(false);
    var o = d.options;
    var at = (d.spawn_points || []).filter(function(p){ return p.name === w.place; })[0];
    if (w.own && !at) return 'fail:the game does not know the place ' + w.place;
    var before = o.starting_spawn_group_guid;
    if (at) o.starting_spawn_group_guid = at.guid;
    o.time_of_day.hour = w.hour;
    o.time_of_day.minute = w.minute;
    o.time_of_day.time_multiplier = w.time_mult;
    o.weather_preset.type = 'GameModeSelectionWeatherType_' + w.weather;
    o.traffic_quantity = 'FreeRoamTrafficQuantity_' + w.traffic;
    o.traffic_mode = 'FreeRoamTrafficMode_' + w.traffic_mode;
    o.experience = 'FreeRoamExperience_' + w.experience;
    o.enable_traffic_collisions = !!w.collisions;
    await GAMEMODESELECTION.saveFreeroamOptions(o);
    if (!early && window.ksUI) ksUI.setOriginAsReturnPage();
    GAMEMODESELECTION.startOpenWorld();
    if (w.own) {
      o.starting_spawn_group_guid = before;
      GAMEMODESELECTION.saveFreeroamOptions(o).catch(function(){});
    }
    return 'started:' + (at ? at.name : '');
  } catch (e) {
    return 'fail:' + String((e && (e.response || e.message)) || e);
  }
})
"###;

/// Join a server by its address from any page, as the game's own "direct
/// connection" window does. Ask again until it answers: "" while waiting,
/// "JoinErrorMessage_..." then. ⚠ Never before the lobby is connected and
/// CurrentCar answers: that crashed the game.
pub const JOIN_DIRECT: &str = r###"
(function(want){
  if (!window.ksUI || !ksUI.request) return '';
  var S = window.__acecmDirect;
  var key = want.ip + ':' + want.tcp;
  if (S && S.key === key) return S.answer;
  S = window.__acecmDirect = {key: key, answer: ''};
  ksUI.request('CarSelectionClient', 'CurrentCar', window, function (d) {
    if (!d || !d.model || !d.model.car_pguid) {
      setTimeout(function () { if (window.__acecmDirect === S) window.__acecmDirect = null; }, 500);
      return;
    }
    ksUI.request('MultiplayerServerList', 'DirectConnectToServer', window, function (r) {
      S.answer = String((r && r.response) || 'none');
    }, {server_ip: want.ip, tcp_port: want.tcp, udp_port: want.udp,
        server_password: want.password, ar_pguid: d.model.car_pguid, as_spectator: false});
  }, {mode: 'ClientCommandsMode_MULTIPLAYER'});
  return '';
})
"###;

/// Ask the lobby for the server list from whatever page is up, the HUD too.
/// (The answer goes past our proxy, which keeps it.)
pub const ASK_LIST: &str = r###"
(function(){
  if (!window.ksUI || !ksUI.request) return 'no-ksUI';
  ksUI.request('MultiplayerServerList', 'ServerList', window, function () {}, {});
  return 'asked';
})()
"###;

pub const REFRESH_LIST: &str = r###"
(function(){
  var el = document.querySelector('ks-page-serverlist');
  if (el && typeof el.getServerList === 'function') {
    el.getServerList();
    return 'refresh';
  }
  if (!window.ksUI) return 'no-ksUI';
  ksUI.goTo('multiplayer.html', 'main/serverlist');
  return 'goto-mp';
})()
"###;

pub const QUIT: &str = r###"
(function(){
  if (!window.ksUI) return 'no-ksUI';
  try {
    // MP / loading pages ignore QuitGame. Home first, then quit.
    try { ksUI.goTo('menu.html', 'main/main'); } catch (e) {}
    ksUI.requestNoResponse('GameMode', 'QuitGame');
    return 'quit';
  } catch (e) {
    return 'fail:' + String(e && e.message || e);
  }
})()
"###;

pub const SELECT: &str = r###"
(async function(want){
  if (!window.VEHICLES) return 'no-VEHICLES';
  /* A game "model" is a TRIPLE: the car, its mechanical configuration (trim)
     and its visual preset (livery) - each pair carrying its own car_guid, and
     SetCurrentCar wants that exact pair. Matching on a flattened string of
     names picks whichever trim sorts first, which is how you ask for a Cup
     car and get the base one. Narrow in that order and only then widen:
        name + mech  ->  name  ->  a name that has it as a part
     checking the top-level list and each model's __uimetadata.presets at
     every step, exactly as the game's own menu resolves it. (A part comes
     last: ks_porsche_992_gt3_r is also a part of ..._gt3_r_rennsport.) */
  var norm = function(x){ return String(x == null ? '' : x).trim().toLowerCase(); };
  var model  = norm(want.model);
  var mech   = norm(want.mech);
  function names(m){
    if (!m) return null;
    return {
      n: norm(m.name) || norm(m.display_name),
      c: norm(m.configuration && m.configuration.name),
      p: norm(m.preset && m.preset.name)
    };
  }
  function byName(m){ var x = names(m); return !!x && !!model && x.n === model; }
  function byMech(m){ return byName(m) && names(m).c === mech; }
  function byTrim(m){ var x = names(m); return !!x && !!mech && x.c === mech; }
  function byPart(m){ var x = names(m); return !!x && !!model && x.n.indexOf(model) >= 0; }
  function presets(m){
    return (m && m.__uimetadata && Array.isArray(m.__uimetadata.presets))
      ? m.__uimetadata.presets : [];
  }
  var list = [];
  try { list = (await VEHICLES.getAllModels()) || []; } catch (e) { list = []; }
  /* right after a session the page is there before its cars are */
  if (!list.length) return 'no-VEHICLES';
  function search(pred){
    var hit = list.find(pred);
    if (hit) return hit;
    for (var i = 0; i < list.length; i++) {
      var p = presets(list[i]).find(pred);
      if (p) return p;
    }
    return null;
  }
  var found = search(byMech) || search(byName) || search(byTrim) || search(byPart);
  /* last resort: the old loose match, so a guid or display-name still works */
  if (!found && model) {
    var loose = function(m){
      var x = [m && m.name, m && m.display_name, m && m.car_guid].join(' ').toLowerCase();
      return x.indexOf(model) >= 0;
    };
    found = search(loose);
  }
  if (!found)
    return 'not-found:' + list.length + ':' + norm(list[0] && list[0].name).slice(0, 60);
  try { await VEHICLES.setCurrent(found); }
  catch (e) { return 'set-fail:' + String(e && e.message || e); }
  var x = names(found) || {};
  var now = (window.CurrentCar && CurrentCar.model &&
             (CurrentCar.model.name || CurrentCar.model.display_name)) || '';
  return 'set:' + [x.n, x.c || '-', x.p || '-'].join('/') + ' now:' + now;
})
"###;

pub const SET_TRACK: &str = r###"
(async function(want){
  if (!window.GAMEMODESELECTION) return 'no-GAMEMODESELECTION';
  function req(cmd, payload){
    return new Promise(function(resolve){
      try {
        GAMEMODESELECTION.Client.request(cmd, payload || {}, function(r){
          resolve(r || {});
        });
      } catch (e) { resolve({error: String(e && e.message || e)}); }
    });
  }
  var mode = 'ClientCommandsMode_SINGLEPLAYER';
  function norm(x){ return String(x == null ? '' : x).trim().toLowerCase(); }
  var item = null, seen = 0;
  try {
    var tl = await req('TrackList', {mode: mode});
    var list = (tl && (tl.track_item || tl.track_items || tl.tracks)) || [];
    if (list && !Array.isArray(list)) list = [list];
    seen = list.length;
    for (var i = 0; i < list.length; i++) {
      var t = list[i] || {};
      if (norm(t.name) === norm(want.name) &&
          norm(t.layout) === norm(want.layout)) { item = t; break; }
    }
    if (!item) {
      // (the event alone is not enough: "Full Time Attack" is on many tracks)
      for (var j = 0; j < list.length; j++) {
        var u = list[j] || {};
        if (norm(u.name) === norm(want.name) && norm(u.event_name) === norm(want.event_name)) {
          item = u; break;
        }
      }
    }
  } catch (e) {}
  if (!item) {
    item = {name: want.name, layout: want.layout,
            event_name: want.event_name || '',
            track_length: want.track_length | 0,
            is_enabled: true, nation: '', continent: ''};
  }
  var r = await req('SetTrack', {mode: mode, track_item: item});
  var resp = (r && (r.response || r.result)) || 'sent';
  var now = '';
  try {
    var c = await req('CurrentTrack', {mode: mode});
    var ci = c && c.track_item;
    if (ci) now = String(ci.name || '') + '/' + String(ci.layout || '');
  } catch (e) {}
  return 'set:' + resp + ' now:' + now + ' from:' + seen +
         (item.image_path ? ' (game item)' : ' (built)');
})
"###;

pub const CURRENT_TRACK: &str = r###"
(async function(){
  if (!window.GAMEMODESELECTION) return '';
  return await new Promise(function(resolve){
    try {
      GAMEMODESELECTION.Client.request('CurrentTrack',
        {mode: 'ClientCommandsMode_SINGLEPLAYER'}, function(r){
          var t = r && r.track_item;
          resolve(t ? String(t.name || '') + '/' + String(t.layout || '') : '');
        });
    } catch (e) { resolve(''); }
  });
})
"###;

pub const CONDITIONS: &str = r###"
(async function(want){
  if (!window.GAMEMODESELECTION) return 'no-GAMEMODESELECTION';
  function req(cmd, payload){
    return new Promise(function(resolve){
      GAMEMODESELECTION.Client.request(cmd, payload || {}, function(r){
        resolve(r || {});
      });
    });
  }
  var wtype = 'GameModeSelectionWeatherType_' + String(want.weather || 'CLEAR').toUpperCase();
  var hour = want.hour | 0;
  var minute = want.minute | 0;
  var mode = String(want.mode || '');
  var data;
  try {
    data = await GAMEMODESELECTION.getGameModeParameters();
  } catch (e) {
    return 'params-fail:' + String(e && (e.message || e.response) || e);
  }
  var typeRes = 'same';
  if (mode && data && data.type !== mode) {
    var tr = await req('SetGameType', {
      mode: 'ClientCommandsMode_SINGLEPLAYER',
      type: mode
    });
    typeRes = (tr && tr.response) || 'set';
    try { data = await GAMEMODESELECTION.getGameModeParameters(); }
    catch (e) { return 'params2-fail:' + String(e && e.message || e); }
  }
  var list = (data && data.weather_data) || [];
  var wd = null;
  for (var i = 0; i < list.length; i++) {
    if (list[i].type === wtype) { wd = list[i]; break; }
  }
  var wres = wd ? 'no-client' : 'no-preset:' + list.length;
  if (wd && want.grip) wd.initial_grip = 'InitialGrip_' + want.grip;
  if (wd && GAMEMODESELECTION.Client) {
    var wr = await req('SetWeather', { weather_data: wd });
    wres = (wr && wr.response) || 'ok';
  }
  var sessions = (GAMEMODESELECTION.Current && GAMEMODESELECTION.Current.sessions)
              || (data && data.sessions) || [];
  var s0 = sessions[0];
  for (var j = 0; j < sessions.length; j++) {
    if (!sessions[j].time_of_day) sessions[j].time_of_day = {};
    sessions[j].time_of_day.hour = hour;
    sessions[j].time_of_day.minute = minute;
    if (want.time_mult != null) sessions[j].time_of_day.time_multiplier = want.time_mult;
  }
  if (s0 && want.opponents != null) {
    s0.num_opponents = want.opponents | 0;
    s0.min_strength = want.min_strength | 0;
    s0.max_strength = want.max_strength | 0;
    s0.aggressivness = want.aggressiveness || 'Safe';
    s0.grid_type = 'GameModeSelectionGridType_AUTO';
    s0.single_make = !!want.single_make;
    /* ⚠ A race with no grid of its own looks for cars of these classes and
       levels, by default only those next to the player's: with none there the
       game divides by zero and closes (0.10.2). All of them, then. */
    if (Array.isArray(s0.class_filter))
      for (var c = 0; c < s0.class_filter.length; c++) s0.class_filter[c] = true;
    if (s0.max_evo_pi > 0) {
      s0.min_pi = Math.floor(s0.min_evo_pi || 0);
      s0.max_pi = Math.ceil(s0.max_evo_pi);
    }
    if (want.starting_position)
      s0.starting_position = want.starting_position | 0;
  }
  if (sessions.length >= 4 && want.practice_min != null) {
    sessions[0].duration = (want.practice_min | 0) * 60;
    sessions[0].duration_type = 'GameModeSelectionDuration_TIME';
    sessions[1].duration = (want.quali_min | 0) * 60;
    sessions[1].duration_type = 'GameModeSelectionDuration_TIME';
    sessions[2].duration = (want.warmup_min | 0) * 60;
    sessions[2].duration_type = 'GameModeSelectionDuration_TIME';
    sessions[3].duration = (want.race_seconds || want.race_laps) | 0;
    sessions[3].duration_type = 'GameModeSelectionDuration_' + (want.race_seconds ? 'TIME' : 'LAPS');
  } else if (s0 && want.duration_min != null && !want.opponents) {
    s0.duration = (want.duration_min | 0) * 60;
    s0.duration_type = 'GameModeSelectionDuration_TIME';
  } else if (s0 && want.race_laps != null && want.opponents != null
             && sessions.length < 4) {
    s0.duration = (want.race_seconds || want.race_laps) | 0;
    s0.duration_type = 'GameModeSelectionDuration_' + (want.race_seconds ? 'TIME' : 'LAPS');
  }
  try {
    await GAMEMODESELECTION.save(data && data.mode, sessions);
  } catch (e) {
    return 'save-fail:' + String(e && (e.message || e.response) || e)
         + ' weather:' + wres;
  }
  var nowW = (window.CurrentGameMode && CurrentGameMode.weather_type) || '';
  var nowT = '';
  var nowAi = '';
  try {
    var cur = GAMEMODESELECTION.Current.sessions[0];
    nowT = String(cur.time_of_day.hour) + ':' + String(cur.time_of_day.minute);
    nowAi = String(cur.num_opponents) + '@' + cur.min_strength + '-' + cur.max_strength;
  } catch (e) {}
  return 'mode:' + ((data && data.type) || mode) + ' setType:' + typeRes
       + ' weather:' + wtype + ' via:' + wres + ' now:' + nowW
       + ' tod:' + nowT + ' ai:' + nowAi;
})
"###;

/// An own grid. The cars and drivers are asked from the game, with the same
/// request its grid page makes: each car comes complete (its guid, presets
/// and paint), so nothing about a car is made up here.
pub const GRID: &str = r###"
(async function(want){
  if (!window.GAMEMODESELECTION || !GAMEMODESELECTION.Client) return 'no-GAMEMODESELECTION';
  function req(cmd, payload){
    return new Promise(function(resolve){
      var done = false;
      function end(r){ if (!done) { done = true; resolve(r || {}); } }
      setTimeout(function(){ end({response: 'timeout'}); }, 9000);
      try { GAMEMODESELECTION.Client.request(cmd, payload || {}, end); }
      catch (e) { end({response: String(e && e.message || e)}); }
    });
  }
  function good(r){ return /_OK$/.test(String(r && r.response || '')); }
  function say(o){ return JSON.stringify(o); }
  function arr(l){ return Array.isArray(l) ? l : Object.keys(l || {}).map(function(k){ return l[k]; }); }
  /* ⚠ The page's own lists are bound to its view: they are filled again, not
     swapped for others. */
  function fill(o, name, list){
    if (!Array.isArray(o[name])) { o[name] = list; return; }
    o[name].length = 0;
    list.forEach(function(x, n){ o[name][n] = x; });
  }
  var at = 'session';
  try {
  var cur = GAMEMODESELECTION.Current;
  if (!cur || !cur.sessions || !cur.sessions.length) {
    try { cur = await GAMEMODESELECTION.getGameModeParameters(); }
    catch (e) { return say({ok: false, error: 'no session: ' + String(e && (e.message || e.response) || e)}); }
  }
  var sessions = (cur && cur.sessions) || [];
  var s0 = sessions[0];
  if (!s0) return say({ok: false, error: 'no session'});
  var auto = want.similar | 0, places = (want.places || []).slice();
  for (var a = 0; a < auto; a++) places.push('');
  var most = s0.track_item && s0.track_item.max_drivers > 1 ? s0.track_item.max_drivers - 1 : 0;
  var cut = most && places.length > most ? places.length - most : 0;
  if (cut) places = places.slice(0, most);

  /* model name -> the liveries seen of it */
  var cars = {}, seen = {}, drivers = [], pool = [], last = '';
  function learn(list){
    arr(list).forEach(function(m){
      if (!m || !m.name) return;
      var k = String(m.name).toLowerCase();
      if ((want.avoid || []).indexOf(k) >= 0) return; /* closes the game: viewer.rs cars_in */
      var id = k + '|' + (m.preset && m.preset.name) + '|' + (m.configuration && m.configuration.name);
      if (seen[id]) return;
      seen[id] = true;
      (cars[k] = cars[k] || []).push(m);
    });
  }
  function short(){
    var need = {};
    if (auto) return false;
    places.forEach(function(p){ var k = p.toLowerCase(); need[k] = (need[k] || 0) + 1; });
    return Object.keys(need).some(function(k){ return (cars[k] || []).length < Math.min(need[k], 4); });
  }
  for (var i = 0; i < 5; i++) {
    at = 'asking for opponents';
    var r = await req('Opponents', {
      num_opponents: Math.max(places.length, 1), single_make: false,
      class_filter: [true, true, true, true, true, true, true, true, true],
      aggressivness_category: want.aggressiveness || 'Safe',
      min_strength: want.min_strength | 0, max_strength: want.max_strength | 0,
      min_pi: Math.floor(s0.min_evo_pi || 0), max_pi: Math.ceil(s0.max_evo_pi || 1000)
    });
    last = String(r.response || '');
    learn(r.all_ai_models); learn(r.models);
    var now = arr(r.opponents);
    if (now.length > drivers.length) drivers = now.slice();
    if (arr(r.all_opponents).length) pool = arr(r.all_opponents);
    if (good(r) && !short()) break;
  }
  var known = Object.keys(cars).length;
  if (!known) return say({ok: false, error: 'no list of opponents (' + (last || 'no answer') + ')'});

  /* cars about as fast as the player's. ⚠ Never left to the game (grid AUTO):
     it looks for cars of the same class within a narrow range, and with none
     there it divides by their number, zero, and closes. */
  if (auto) {
    var mine = Number(s0.player_pi) || 0;
    var pool0 = Object.keys(cars).filter(function(k){ return cars[k][0].is_ai_drivable !== false; }).map(function(k){
      var pi = Number(cars[k][0].performance_indicator) || 0;
      return {name: cars[k][0].name, off: mine && pi ? Math.abs(pi - mine) : 1000};
    });
    function mix(l){ for (var x = l.length - 1; x > 0; x--) { var y = Math.floor(Math.random() * (x + 1)), z = l[x]; l[x] = l[y]; l[y] = z; } return l; }
    mix(pool0).sort(function(x, y){ return x.off - y.off; });
    var range = ((Number(s0.max_evo_pi) || 43) - (Number(s0.min_evo_pi) || 7)) / 10;
    /* (the nearest, with some to spare so that no two races are the same:
       all within the range put a Countach among small roadsters) */
    var near = pool0.filter(function(c, n){ return n < 6 || (n < places.length + 4 && c.off <= range); });
    if (!near.length) return say({ok: false, error: 'the AI cannot drive any of these cars', known: known});
    mix(near);
    places = places.map(function(p, n){ return near[n % near.length].name; });
  }

  at = 'choosing the cars';
  var used = {}, models = [], missing = [];
  places.forEach(function(p){
    var k = p.toLowerCase(), all = cars[k];
    if (!all) { if (missing.indexOf(p) < 0) missing.push(p); return; }
    var n = used[k] = (used[k] || 0) + 1;
    models.push(Object.assign({}, all[(n - 1) % all.length]));
  });
  if (!models.length) return say({ok: false, error: 'the AI cannot drive any of these cars', missing: missing, known: known});

  var ids = {};
  drivers.forEach(function(d){ ids[d.int_id] = true; });
  /* (of the skill asked for; with too few of those, any) */
  for (var j = 0; j < pool.length * 2 && drivers.length < models.length; j++) {
    var d = pool[j % pool.length], st = Math.round((d.overall_strength || 0) * 100);
    if (ids[d.int_id] || (j < pool.length && (st < want.min_strength || st > want.max_strength))) continue;
    ids[d.int_id] = true;
    drivers.push(d);
  }
  if (drivers.length < models.length)
    return say({ok: false, error: 'only ' + drivers.length + ' drivers for ' + models.length + ' cars'});
  at = 'setting the cars';
  fill(s0, 'models', models);
  fill(s0, 'opponents', drivers.slice(0, models.length));
  s0.grid_type = 'GameModeSelectionGridType_CUSTOM';
  s0.single_make = false;
  s0.num_opponents = models.length;
  at = 'saving';
  try { await GAMEMODESELECTION.save(cur.mode, sessions, cur.type); }
  catch (e) { return say({ok: false, error: 'not saved: ' + String(e && (e.message || e.response) || e)}); }

  /* what the game says it has now, not what it was told */
  var has = [];
  try {
    var back = await GAMEMODESELECTION.getGameModeParameters();
    has = arr(((back.sessions || [])[0] || {}).models);
  } catch (e) {}
  var same = has.length === models.length && has.every(function(m, n){ return m.name === models[n].name; });
  return say({ok: same, error: same ? '' : 'it has ' + has.length + ' of ' + models.length + ' cars', cars: models.length,
              cut: cut, missing: missing, known: known, names: models.map(function(m){ return m.name; })});
  } catch (e) {
    try { GAMEMODESELECTION.Current.sessions[0].grid_type = 'GameModeSelectionGridType_AUTO'; } catch (x) {}
    return say({ok: false, error: at + ': ' + String(e && (e.message || e.response) || e)});
  }
})
"###;
