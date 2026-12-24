/* ACECM UI - evoview. One of the ordered classic scripts listed in
   index.html; they share one global scope (see 01-core.js). */
/* -------------------------------------------------------------- evoview -- */
/* evoview's driving mode: pick a track and a car, set it up, Drive.
   `evoview <content.kspkg> --track <id> --drive-car <car>` plus EVOVIEW_*
   environment variables, launched by the backend (evodrive.rs).

   ⚠ evoview grows features on branches that land at different times, so
   every option here is ONE ENTRY in a table, and it shows only when the
   installed evoview.exe contains its token (an EVOVIEW_* name, a flag or a
   wheel role - the backend reads the exe). Anything this build does not know
   yet sits under "Coming with a newer evoview" instead of being sent and
   silently ignored. Adding a feature = adding a line here, nothing else.

   Knob fields:
     id       profile key (prof.knobs[id])
     pages    which pages draw it: drive / graphics / controls
     group    heading it sits under
     env      the EVOVIEW_* variable it sets
     kind     select | toggle | range | text
     placeholder/max  text: grey hint inside the box, and its length limit
     options  select: [value, label] or {v, label, env: {VAR: value}} when one
              choice sets other variables (weather). '' = evoview's default,
              nothing is sent
     on/off   toggle: the value sent when ticked / unticked (null = nothing)
     min/max/step/def  range: def is evoview's own default, never sent
     when     shown and sent only while this holds (v = another knob's value)
     needs    tokens the exe must contain (default: the variable(s) it sets) */
const EVO_KNOBS = [
  // ---- driving
  { id: 'wheel', pages: ['drive'], group: 'Driving', env: 'EVOVIEW_WHEEL', kind: 'toggle',
    label: 'Steering wheel', on: '1', off: null, def: true,
    hint: 'Wheel, pedals and force feedback (wheel.cfg). Off: keyboard.' },
  { id: 'rigcar', pages: ['drive'], group: 'Driving', env: 'EVOVIEW_RIGCAR', kind: 'toggle',
    label: 'Full physics', on: '1', off: null, def: true,
    hint: 'The per-wheel car: tyre temperatures, TC and ABS. Off: the simpler model.' },
  { id: 'cam', pages: ['drive'], group: 'Driving', env: 'EVOVIEW_CAM', kind: 'select',
    label: 'Camera', options: [['', 'Near chase'], ['cockpit', 'Cockpit'], ['dash', 'Dash'],
      ['bonnet', 'Bonnet'], ['bumper', 'Bumper'], ['farchase', 'Far chase'],
      ['chase', 'Viewer chase'], ['tv', 'TV cameras'], ['free', 'Free camera']],
    hint: 'Where you start. C cycles cameras while driving.' },
  { id: 'units', pages: ['drive'], group: 'Driving', env: 'EVOVIEW_SPEED_UNITS', kind: 'select',
    label: 'Speed', options: [['', 'km/h'], ['mph', 'mph']],
    hint: 'Units on the driving cluster and the pit HUD.' },
  { id: 'pad', pages: ['drive'], group: 'Controller', env: 'EVOVIEW_PAD', kind: 'toggle',
    label: 'Gamepad', on: null, off: '0', def: true,
    hint: 'Xbox-style controller (XInput). Touch it and it drives; a key hands back.' },
  { id: 'padassist', pages: ['drive'], group: 'Controller', env: 'EVOVIEW_PAD_ASSIST', kind: 'toggle',
    label: 'Steering assist', on: null, off: '0', def: true, when: v => v('pad') !== false,
    hint: 'Full stick turns the front tyres to their grip limit, and the car helps catch slides. Needs Full physics.' },
  { id: 'padrumble', pages: ['drive'], group: 'Controller', env: 'EVOVIEW_PAD_RUMBLE', kind: 'range',
    label: 'Rumble', min: 0, max: 1, step: 0.05, def: 0.4, when: v => v('pad') !== false,
    fmt: x => Math.round(x * 100) + ' %', hint: 'Tyre slip, kerbs and ABS. 0 = off.' },
  // ---- session
  { id: 'tod', pages: ['drive'], group: 'Session', env: 'EVOVIEW_TOD', kind: 'select',
    label: 'Time of day', options: [['', 'Default light'], ['07:00', '07:00 morning'],
      ['10:00', '10:00'], ['13:00', '13:00 midday'], ['16:00', '16:00 afternoon'],
      ['18:30', '18:30 golden hour'], ['20:00', '20:00 dusk'], ['22:00', '22:00 night']],
    hint: 'O / U move the clock 15 min while driving (Shift: 1 h), ; runs it.' },
  { id: 'weather', pages: ['drive'], group: 'Session', kind: 'select', label: 'Weather',
    options: [{ v: '', label: 'Dry' },
              { v: 'wet', label: 'Wet track', env: { EVOVIEW_WET: '1' } },
              { v: 'light', label: 'Light rain', env: { EVOVIEW_RAIN: '0.4' } },
              { v: 'rain', label: 'Heavy rain', env: { EVOVIEW_RAIN: '1' } }],
    hint: 'Ctrl+F5 changes it while driving.' },
  { id: 'tyres', pages: ['drive'], group: 'Session', env: 'EVOVIEW_TYRES', kind: 'select',
    label: 'Tyres', options: [['', 'Auto (wets in rain)'], ['dry', 'Dry'], ['wet', 'Wet']] },
  // ---- picture (Drive shows the upscaler too: it is the one people change)
  { id: 'upscaler', pages: ['drive', 'graphics'], group: 'Upscaler', env: 'EVOVIEW_UPSCALER',
    kind: 'select', label: 'Upscaler', options: [['', 'TAA'], ['dlss', 'DLSS (NVIDIA)'],
      ['fsr', 'FSR 3.1 (any GPU)']] },
  { id: 'dlss_q', pages: ['drive', 'graphics'], group: 'Upscaler', env: 'EVOVIEW_DLSS_QUALITY',
    kind: 'select', label: 'DLSS quality', when: v => v('upscaler') === 'dlss',
    options: [['', 'Quality'], ['dlaa', 'DLAA (native)'], ['ultraquality', 'Ultra quality'],
      ['balanced', 'Balanced'], ['performance', 'Performance'],
      ['ultraperformance', 'Ultra performance']] },
  { id: 'fsr_q', pages: ['drive', 'graphics'], group: 'Upscaler', env: 'EVOVIEW_FSR_QUALITY',
    kind: 'select', label: 'FSR quality', when: v => v('upscaler') === 'fsr',
    options: [['', 'Quality'], ['native', 'Native AA'], ['balanced', 'Balanced'],
      ['performance', 'Performance'], ['ultraperformance', 'Ultra performance']] },
  { id: 'scale', pages: ['drive', 'graphics'], group: 'Upscaler', env: 'EVOVIEW_RENDER_SCALE',
    kind: 'range', label: 'Render scale', min: 0.5, max: 1, step: 0.05, def: 1,
    when: v => !v('upscaler'), fmt: x => Math.round(x * 100) + ' %',
    hint: 'Below 100 % TAA upsamples to the window. 80 % is slightly softer and much lighter on the graphics card.' },
  // ---- pits (gfx-pits)
  { id: 'pit_start', pages: ['drive'], group: 'Pits', env: 'EVOVIEW_PIT_START', kind: 'select',
    label: 'Start', options: [['', 'On track'], ['box', 'Pit box'], ['garage', 'Garage'],
      ['lane', 'Pit lane']] },
  { id: 'pit_rules', pages: ['drive'], group: 'Pits', env: 'EVOVIEW_PIT_RULES', kind: 'select',
    label: 'Pit lane rules', options: [['', 'Practice (60 km/h)'], ['race', 'Race (50 km/h)'],
      ['off', 'Limit only, no penalties']] },
  { id: 'pit_limiter', pages: ['drive'], group: 'Pits', env: 'EVOVIEW_PIT_LIMITER', kind: 'toggle',
    label: 'Start with the pit limiter on', on: '1', off: null, def: false },
  // ---- race: AI opponents (race.rs)
  { id: 'ai', pages: ['drive'], group: 'Race', env: 'EVOVIEW_AI', kind: 'range',
    label: 'Opponents', min: 0, max: 15, step: 1, def: 0,
    hint: 'AI cars on the grid. Each costs about 0.8 ms of CPU per frame.' },
  { id: 'ai_start', pages: ['drive'], group: 'Race', env: 'EVOVIEW_AI_START', kind: 'select',
    label: 'Start', options: [['', 'Standing start'], ['rolling', 'Rolling start']],
    when: v => Number(v('ai')) > 0 },
  { id: 'ai_grid', pages: ['drive'], group: 'Race', env: 'EVOVIEW_AI_GRID_POS', kind: 'select',
    label: 'Your grid slot', options: [['', 'Middle of the grid'], ['1', 'Pole position']],
    when: v => Number(v('ai')) > 0 },
  { id: 'ai_pace', pages: ['drive'], group: 'Race', env: 'EVOVIEW_AI_PACE', kind: 'select',
    label: 'Opponent pace', options: [['', 'Mixed'], ['0.96,1.0', 'Fast'], ['0.85,0.93', 'Easier']],
    when: v => Number(v('ai')) > 0 },
  // ---- driver aids at the start
  { id: 'no_tc', pages: ['drive'], group: 'Aids', env: 'EVOVIEW_NO_TC', kind: 'toggle',
    label: 'Remove the car’s traction control', on: '1', off: null, def: false,
    hint: 'T switches TC off for the drive; this takes it out entirely.' },
  { id: 'no_abs', pages: ['drive'], group: 'Aids', env: 'EVOVIEW_NO_ABS', kind: 'toggle',
    label: 'Remove the car’s ABS', on: '1', off: null, def: false },
  // ---- graphics
  { id: 'max_fps', pages: ['graphics'], group: 'Frame rate', env: 'EVOVIEW_MAX_FPS', kind: 'select',
    label: 'Frame cap', options: [['', '60'], ['90', '90'], ['120', '120'], ['144', '144'],
      ['165', '165'], ['240', '240'], ['0', 'Uncapped']] },
  { id: 'novsync', pages: ['graphics'], group: 'Frame rate', env: 'EVOVIEW_NOVSYNC', kind: 'toggle',
    label: 'Vsync off', on: '1', off: null, def: false, hint: 'Still held to the frame cap.' },
  { id: 'sharpen', pages: ['graphics'], group: 'Image', env: 'EVOVIEW_SHARPEN', kind: 'range',
    label: 'Sharpening', min: 0, max: 2, step: 0.05, def: 0.5,
    hint: 'Above 0.5 the picture gains detail that is not in the textures: a fine grain.' },
  { id: 'taa_move', pages: ['graphics'], group: 'Image', env: 'EVOVIEW_TAA_MOVE_W', kind: 'range',
    label: 'TAA in motion', min: 0.1, max: 0.35, step: 0.01, def: 0.2,
    hint: 'Higher: sharper moving scenery, more shimmer.' },
  { id: 'mblur', pages: ['graphics'], group: 'Image', env: 'EVOVIEW_MOTION_BLUR', kind: 'range',
    label: 'Motion blur', min: 0, max: 1, step: 0.05, def: 0,
    fmt: x => x ? Math.round(x * 100) + ' %' : 'off',
    hint: 'Shutter as a share of a 60 Hz frame. Off by default while driving; / toggles it.' },
  { id: 'blur_rot', pages: ['graphics'], group: 'Image', env: 'EVOVIEW_BLUR_ROT', kind: 'range',
    label: 'Blur when turning', min: 0, max: 1, step: 0.05, def: 0.35,
    when: v => Number(v('mblur')) > 0, fmt: x => Math.round(x * 100) + ' %' },
  { id: 'dof', pages: ['graphics'], group: 'Image', env: 'EVOVIEW_DOF', kind: 'toggle',
    label: 'Depth of field on TV cameras', on: null, off: '0', def: true },
  { id: 'ev_track', pages: ['graphics'], group: 'Look', env: 'EVOVIEW_EV_TRACK', kind: 'range',
    label: 'Brightness', min: -1.5, max: 1, step: 0.1, def: -0.5,
    fmt: x => (x > 0 ? '+' : '') + Number(x).toFixed(1) + ' EV', hint: 'Outdoors; the cockpit follows.' },
  { id: 'clarity', pages: ['graphics'], group: 'Look', env: 'EVOVIEW_CLARITY', kind: 'range',
    label: 'Local contrast', min: 0, max: 0.5, step: 0.05, def: 0,
    fmt: x => x ? String(x) : 'off', hint: 'Brings out detail in trees and stands; strong values look like a filter.' },
  { id: 'shafts', pages: ['graphics'], group: 'Look', env: 'EVOVIEW_SHAFTS', kind: 'range',
    label: 'Sun shafts', min: 0, max: 0.5, step: 0.05, def: 0,
    fmt: x => x ? String(x) : 'off', hint: 'Light rays through trees and stands when the sun is low.' },
  { id: 'tex_lod', pages: ['graphics'], group: 'Image', env: 'EVOVIEW_TEX_LOD', kind: 'select',
    label: 'Track textures', options: [['', 'Auto (full; very large tracks trim the biggest)'], ['0', 'Full'], ['1', 'Half']] },
  { id: 'lod_quality', pages: ['graphics'], group: 'Image', env: 'EVOVIEW_LOD_QUALITY', kind: 'select',
    label: 'Scenery detail', options: [['low', 'Low (fastest)'], ['', 'Medium'], ['high', 'High'], ['ultra', 'Ultra']],
    hint: 'How far detailed trees, grass and stands are kept, as the game’s LOD setting. Low leaves bare patches in distant grass.' },
  // ---- head movement (gfx-camera); defaults are the game's camerasettings
  { id: 'cam_head', pages: ['graphics'], group: 'Head movement', env: 'EVOVIEW_CAM_HEAD',
    kind: 'toggle', label: 'Head movement in the car', on: null, off: '0', def: true },
  { id: 'cam_move', pages: ['graphics'], group: 'Head movement', env: 'EVOVIEW_CAM_MOVE',
    kind: 'range', label: 'Movement', min: 0, max: 2, step: 0.05, def: 0.8,
    when: v => v('cam_head') !== false },
  { id: 'cam_horizon', pages: ['graphics'], group: 'Head movement', env: 'EVOVIEW_CAM_HORIZON',
    kind: 'range', label: 'Horizon lock', min: 0, max: 1, step: 0.05, def: 0.4,
    when: v => v('cam_head') !== false },
  { id: 'cam_scale', pages: ['graphics'], group: 'Head movement', env: 'EVOVIEW_CAM_HEAD_SCALE',
    kind: 'range', label: 'Head offset', min: 0, max: 3, step: 0.1, def: 1, fmt: x => '×' + x,
    when: v => v('cam_head') !== false },
  { id: 'cam_lp', pages: ['graphics'], group: 'Head movement', env: 'EVOVIEW_CAM_LP_HZ',
    kind: 'range', label: 'Body filter', min: 0, max: 10, step: 0.5, def: 3,
    fmt: x => x ? x + ' Hz' : 'off', hint: 'Smooths kerb and bump jitter out of the view.',
    when: v => v('cam_head') !== false },
  { id: 'cam_lws', pages: ['graphics'], group: 'Head movement', env: 'EVOVIEW_CAM_LWS_GAIN',
    kind: 'range', label: 'Look with steer', min: 0, max: 2, step: 0.05, def: 0,
    fmt: x => x ? String(x) : 'off', when: v => v('cam_head') !== false },
  { id: 'cam_dash', pages: ['graphics'], group: 'Head movement', env: 'EVOVIEW_CAM_DASH',
    kind: 'range', label: 'Dash camera share', min: 0, max: 1, step: 0.05, def: 0,
    when: v => v('cam_head') !== false },
  { id: 'cam_bonnet', pages: ['graphics'], group: 'Head movement', env: 'EVOVIEW_CAM_BONNET',
    kind: 'range', label: 'Bonnet camera share', min: 0, max: 1, step: 0.05, def: 0.1,
    when: v => v('cam_head') !== false },
  // ---- force feedback, on top of the game's own FFB settings
  { id: 'ffb_invert', pages: ['controls'], group: 'Force feedback', env: 'EVOVIEW_FFB_INVERT',
    kind: 'toggle', label: 'Invert force feedback', on: '1', off: null, def: false },
  { id: 'ffb_damper', pages: ['controls'], group: 'Force feedback', env: 'EVOVIEW_FFB_DAMPER',
    kind: 'range', label: 'Damper', min: 0, max: 1, step: 0.05, def: 0.1 },
  { id: 'ffb_smooth', pages: ['controls'], group: 'Force feedback', env: 'EVOVIEW_FFB_SMOOTH',
    kind: 'range', label: 'Smoothing', min: 0, max: 0.9, step: 0.05, def: 0 },
  { id: 'ffb_damp_scale', pages: ['controls'], group: 'Force feedback', env: 'EVOVIEW_FFB_DAMP_SCALE',
    kind: 'range', label: 'Dynamic damping', min: 0, max: 1.5, step: 0.05, def: 1,
    fmt: x => Math.round(x * 100) + ' %',
    hint: 'Scales the game’s Dynamic damping: a light resistance to fast steering that grows with speed. Its effect is small.' },
  { id: 'ffb_softclip', pages: ['controls'], group: 'Force feedback', env: 'EVOVIEW_FFB_SOFTCLIP',
    kind: 'toggle', label: 'Soft clipping', on: '1', off: null, def: false,
    hint: 'Rounds off the strongest forces instead of flattening them, so a slide still has feel at the top end.' },
  { id: 'ffb_min_force', pages: ['controls'], group: 'Force feedback', env: 'EVOVIEW_FFB_MIN_FORCE',
    kind: 'range', label: 'Minimum force', min: 0, max: 0.2, step: 0.01, def: 0,
    fmt: x => x ? Math.round(x * 100) + ' %' : 'off',
    hint: 'Lifts small forces past your wheel’s dead zone (belt and gear wheels).' },
  // the game's FFB enhancements; leftmost = the value in the game's settings
  ...[['ffb_curbs', 'EVOVIEW_FFB_CURBS', 'Kerbs', 'A buzz over kerbs, grass and gravel, set by each surface.'],
      ['ffb_gforce', 'EVOVIEW_FFB_GFORCE', 'Bumps', 'Road texture, stronger the harder the car is jolted up and down.'],
      ['ffb_slips', 'EVOVIEW_FFB_SLIPS', 'Slips', 'A vibration once the tyres slide past their grip: wheelspin, lock-ups and drifts.'],
      ['ffb_abs', 'EVOVIEW_FFB_ABS', 'ABS', 'Pulses while ABS is working.']].map(([id, env, label, hint]) => (
    { id, pages: ['controls'], group: 'Force feedback effects', env,
      kind: 'range', label, min: -0.05, max: 1, step: 0.05, def: -0.05,
      fmt: x => x < 0 ? 'as in game' : Math.round(x * 100) + ' %', hint })),
];

/* Wheel roles in %APPDATA%\evoview\wheel.cfg. `needs` is the literal the exe
   must carry for the role to do anything (the wizard's own role list);
   `game` is the game action whose button evoview borrows when wheel.cfg
   leaves the role out ([InputAction, payload], payload 1 down / 2 up).
   ⚠ cam_next / look_back are PROPOSED names: no evoview branch reads them
   yet, so they stay under "Coming" until one does. */
const EVO_ROLES = [
  { role: 'steer', label: 'Steering', kind: 'axis', group: 'Axes',
    none: 'X axis of the force-feedback base' },
  { role: 'throttle', label: 'Throttle', kind: 'axis', group: 'Axes', none: 'Y axis of the base' },
  { role: 'brake', label: 'Brake', kind: 'axis', group: 'Axes', none: 'Rz axis of the base' },
  { role: 'clutch', label: 'Clutch', kind: 'axis', group: 'Axes' },
  { role: 'handbrake', label: 'Handbrake', kind: 'either', group: 'Axes' },
  { role: 'shift_up', label: 'Shift up', kind: 'button', group: 'Gears' },
  { role: 'shift_down', label: 'Shift down', kind: 'button', group: 'Gears' },
  ...[1, 2, 3, 4, 5, 6, 7].map(n => ({ role: 'h' + n, label: 'H shifter ' + n,
    kind: 'button', group: 'Gears', needs: 'hr' })),
  { role: 'hr', label: 'H shifter reverse', kind: 'button', group: 'Gears' },
  { role: 'starter', label: 'Starter', kind: 'button', group: 'Car' },
  { role: 'bias_up', label: 'Brake bias forward', kind: 'button', group: 'Cockpit aids', game: [148, 2] },
  { role: 'bias_down', label: 'Brake bias rearward', kind: 'button', group: 'Cockpit aids', game: [148, 1] },
  { role: 'tc_up', label: 'TC up', kind: 'button', group: 'Cockpit aids', game: [140, 2] },
  { role: 'tc_down', label: 'TC down', kind: 'button', group: 'Cockpit aids', game: [140, 1] },
  { role: 'abs_up', label: 'ABS up', kind: 'button', group: 'Cockpit aids', game: [144, 2] },
  { role: 'abs_down', label: 'ABS down', kind: 'button', group: 'Cockpit aids', game: [144, 1] },
  { role: 'pit_limiter', label: 'Pit limiter', kind: 'button', group: 'Pits', needs: 'pit_menu', game: [138, null] },
  { role: 'pit_menu', label: 'Pit menu', kind: 'button', group: 'Pits' },
  { role: 'pit_up', label: 'Pit menu up', kind: 'button', group: 'Pits', needs: 'pit_menu', game: [140, 2] },
  { role: 'pit_down', label: 'Pit menu down', kind: 'button', group: 'Pits', needs: 'pit_menu', game: [140, 1] },
  { role: 'pit_left', label: 'Pit menu left', kind: 'button', group: 'Pits', needs: 'pit_menu', game: [144, 1] },
  { role: 'pit_right', label: 'Pit menu right', kind: 'button', group: 'Pits', needs: 'pit_menu', game: [144, 2] },
  { role: 'pit_ok', label: 'Pit menu OK', kind: 'button', group: 'Pits', needs: 'pit_menu' },
  { role: 'pit_return', label: 'Back to pits', kind: 'button', group: 'Pits', needs: 'pit_return' },
  { role: 'cam_next', label: 'Next camera', kind: 'button', group: 'View' },
  { role: 'look_back', label: 'Look back', kind: 'button', group: 'View' },
];

/* Keys evoview handles while driving on a track that its printed key list
   (render.rs KEYS, shown above these) does not spell out. */
const EVO_KEYS_EXTRA = [
  ['cameras', 'C / Shift+C next / previous camera: the car’s own, TV, chase, free'],
  ['car', 'Enter drops the car where the free camera is looking'],
  ['aids', 'T traction control on / off, A ABS on / off'],
  ['wheel', 'Numpad + / − force-feedback strength (kept in ffb.cfg)'],
  ['time', 'O / U time of day ±15 min (Shift: 1 h), ; runs the clock'],
];

let evoProf = null;      // the working Drive profile (config "evoview")
let evoEnvSet = null;    // EVOVIEW_* names the installed exe knows
let evoPoll = null;
let evoSaveT = null;

function evoProfile(saved) {
  const p = Object.assign({ track: '', layout: '', car: '', livery: '', setup: '',
                            knobs: {} }, saved || {});
  if (!p.knobs || typeof p.knobs !== 'object') p.knobs = {};
  return p;
}
function evoSave() {
  clearTimeout(evoSaveT);
  evoSaveT = setTimeout(() => api('evoview/profile', evoProf), 500);
}
function evoVal(id) {
  const k = EVO_KNOBS.find(x => x.id === id);
  const v = evoProf && evoProf.knobs[id];
  return v === undefined ? (k && k.kind === 'select' ? '' : k && k.def) : v;
}
function evoOpt(o) {
  return Array.isArray(o) ? { v: o[0], label: o[1] } : o;
}
// the variables one knob can set - what the exe must know for it to show
function evoNeeds(k) {
  if (k.needs) return [].concat(k.needs);
  if (k.env) return [k.env];
  const out = new Set();
  (k.options || []).forEach(o => Object.keys(evoOpt(o).env || {}).forEach(e => out.add(e)));
  return [...out];
}
function evoHas(k) {
  return !!evoEnvSet && evoNeeds(k).every(n => evoEnvSet.has(n));
}
// the knob table turned into EVOVIEW_* values for one launch; `pages` keeps
// only the knobs drawn on those pages (a replay takes the graphics ones)
function evoEnv(pages) {
  const env = {};
  EVO_KNOBS.forEach(k => {
    if (pages && !k.pages.some(pg => pages.includes(pg))) return;
    if (!evoHas(k) || (k.when && !k.when(evoVal))) return;
    const v = evoVal(k.id);
    if (k.kind === 'toggle') {
      const out = v ? k.on : k.off;
      if (out != null) env[k.env] = out;
    } else if (k.kind === 'range') {
      if (v != null && Number(v) !== Number(k.def)) env[k.env] = String(v);
    } else {
      const o = (k.options || []).map(evoOpt).find(x => x.v === v);
      if (o && o.env) Object.assign(env, o.env);
      else if (v !== '' && v != null && k.env) env[k.env] = String(v);
    }
  });
  return env;
}

/* One knob as a form control, in the style the other pages use: label.f
   with a select, label.ctl with a checkbox, or a slider whose label carries
   its value. `changed()` is called after the profile is updated (the group
   repaints, so knobs with a `when` come and go). */
function evoKnob(k, changed) {
  const set = v => { evoProf.knobs[k.id] = v; evoSave(); };
  const v = evoVal(k.id);
  let node;
  if (k.kind === 'toggle') {
    node = el('label', 'ctl');
    const cb = el('input');
    cb.type = 'checkbox';
    cb.checked = !!v;
    cb.onchange = () => { set(cb.checked); changed(true); };
    node.append(cb, el('span', null, esc(k.label)
      + (k.hint ? `<div class="tiny dim">${esc(k.hint)}</div>` : '')));
    return node;
  }
  node = el('label', 'f evo-knob');
  const cap = el('span');
  node.append(cap);
  if (k.kind === 'text') {
    cap.textContent = k.label;
    const t = el('input');
    t.type = 'text';
    t.value = v || '';
    t.placeholder = k.placeholder || '';
    if (k.max) t.maxLength = k.max;
    t.spellcheck = false;
    // saved as you type; the group repaints (knobs with a `when`) on leaving
    t.oninput = () => set(t.value.trim());
    t.onchange = () => changed(true);
    node.append(t);
  } else if (k.kind === 'range') {
    const shown = x => (k.fmt ? k.fmt(Number(x)) : String(x));
    const paint = x => {
      cap.innerHTML = esc(k.label) + ' <b>' + esc(shown(x)) + '</b>'
        + (Number(x) === Number(k.def) ? ' <i class="tiny dim">default</i>' : '');
    };
    const r = el('input');
    r.type = 'range';
    r.min = k.min; r.max = k.max; r.step = k.step;
    r.value = v;
    r.oninput = () => paint(r.value);
    r.onchange = () => { set(Number(r.value)); changed(true); };
    // double-click puts evoview's own default back
    r.ondblclick = () => { r.value = k.def; paint(k.def); set(k.def); changed(true); };
    r.title = 'Double-click for the default (' + shown(k.def) + ')';
    paint(v);
    node.append(r);
  } else {
    cap.textContent = k.label;
    const s = el('select');
    (k.options || []).map(evoOpt).forEach(o => {
      const op = el('option', null, esc(o.label));
      op.value = o.v;
      if (o.v === v) op.selected = true;
      s.append(op);
    });
    s.onchange = () => { set(s.value); changed(true); };
    node.append(s);
  }
  if (k.hint) node.append(el('div', 'tiny dim evo-hint', esc(k.hint)));
  return node;
}

/* The knobs for one page, grouped. What this evoview does not know yet goes
   into a closed "Coming" list rather than being offered and ignored. */
function evoKnobs(box, page, opts) {
  opts = opts || {};
  const paint = () => {
    box.innerHTML = '';
    const mine = EVO_KNOBS.filter(k => k.pages.includes(page)
      && (!opts.groups || opts.groups.includes(k.group)));
    const groups = [...new Set(mine.map(k => k.group))];
    const later = [];
    groups.forEach(g => {
      const ks = mine.filter(k => k.group === g);
      const live = ks.filter(evoHas);
      ks.filter(k => !evoHas(k)).forEach(k => later.push(k));
      if (!live.length) return;
      const sec = el('div', 'evo-group');
      if (!opts.flat) sec.append(el('div', 'evo-ghead', esc(g)));
      const grid = el('div', 'evo-grid');
      live.filter(k => !k.when || k.when(evoVal))
        .forEach(k => grid.append(evoKnob(k, () => paint())));
      sec.append(grid);
      box.append(sec);
    });
    if (later.length && !opts.noLater) {
      const d = el('details', 'evo-later');
      d.append(el('summary', 'tiny', 'Coming with a newer evoview (' + later.length + ')'));
      d.append(el('div', 'tiny dim', later.map(k => esc(k.label)
        + ' <span class="evo-tok">' + esc(evoNeeds(k).join(', ')) + '</span>').join('<br>')));
      box.append(d);
    }
  };
  paint();
  return paint;
}

/* A searchable picker dialog in the Play page's style (pk-veil / pk-box /
   drive-row). rows: [{key, img, title, sub, tag}] */
function evoPicker(title, rows, cur, onPick) {
  const veil = el('div', 'pk-veil');
  const box = el('div', 'pk-box pk-wide');
  const head = el('div', 'pk-head');
  const search = el('input');
  search.placeholder = 'Filter…';
  const x = el('button', 'pk-x', '×');
  const body = el('div', 'pk-body');
  const list = el('div', 'list drive-list');
  head.append(el('h3', null, esc(title)), search, x);
  body.append(list);
  box.append(head, body);
  veil.append(box);
  document.body.append(veil);
  const close = () => { veil.remove(); document.removeEventListener('keydown', onKey); };
  const onKey = e => { if (e.key === 'Escape') close(); };
  document.addEventListener('keydown', onKey);
  x.onclick = close;
  veil.onclick = e => { if (e.target === veil) close(); };
  const paint = () => {
    const q = search.value.trim().toLowerCase();
    list.innerHTML = '';
    const hits = rows.filter(r => !q || (r.title + ' ' + r.sub).toLowerCase().includes(q));
    if (!hits.length) { list.append(el('div', 'empty', 'No matches')); return; }
    hits.forEach(r => {
      const row = el('div', 'drive-row' + (r.key === cur ? ' on' : ''));
      if (r.img) {
        const img = el('img');
        img.loading = 'lazy';
        img.alt = '';
        img.src = r.img;
        img.onerror = () => { img.style.visibility = 'hidden'; };
        row.append(img);
      }
      const t = el('div', 'grow');
      t.innerHTML = `<div class="name">${esc(r.title)}</div>`
        + `<div class="tiny dim">${esc(r.sub)}</div>`;
      row.append(t);
      if (r.tag) row.append(el('span', 'pill warn', esc(r.tag)));
      row.onclick = () => { close(); onPick(r.key); };
      list.append(row);
    });
    const on = list.querySelector('.on');
    if (on && !q) on.scrollIntoView({ block: 'center' });
  };
  search.oninput = paint;
  paint();
  search.focus();
}

/* The chosen car / track as a picture card that opens its picker (the Play
   page's .drive-pick). */
function evoTile(box, img, title, sub, open) {
  box.innerHTML = '';
  box.classList.toggle('empty-pick', !img);
  if (img) {
    const i = el('img');
    i.alt = '';
    i.src = img.replace('small=1&', '');  // (the lists' size is too small here)
    i.onerror = () => { i.remove(); box.classList.add('empty-pick'); };
    box.append(i);
  }
  const bar = el('div', 'dp-bar');
  const t = el('div', 'grow');
  t.innerHTML = `<b>${esc(title || 'Nothing selected')}</b>`
    + (sub ? `<div class="dp-sub">${esc(sub)}</div>` : '');
  bar.append(t, el('span', 'dp-kebab', '⋮'));
  box.append(bar);
  box.onclick = open;
  box.title = 'Click to choose';
}

// AC1 content (ac1:<folder>) shows the AC1 install's own pictures, as the
// Convert page does
const evoCarImg = c => c.ac1
  ? 'api/convert/preview?thumb=1&car=' + encodeURIComponent(c.folder)
  : 'api/thumb/car?small=1&id=' + encodeURIComponent(c.id)
    + (c.preset ? '&preset=' + encodeURIComponent(c.preset) : '') + picV();
const evoTrackImg = f => String(f).startsWith('ac1:')
  ? 'api/convert/track_preview?thumb=1&car=' + encodeURIComponent(String(f).slice(4))
  : 'api/thumb/track?small=1&folder=' + encodeURIComponent(f);
const evoTag = x => (x.ac1 ? 'AC1' : (x.mod ? 'mod' : ''));
const evoKm = m => (m ? (m / 1000).toFixed(m < 10000 ? 2 : 1) + ' km' : '');

/* ---------------------------------------------------------------- Drive -- */
async function evoDrivePage() {
  const d = await api('evoview/catalog');
  const p = $('#page');
  p.innerHTML = '';
  if (!d || !d.ok) {
    p.append(el('div', 'err', esc((d && d.error) || 'evoview is not available')));
    return;
  }
  evoProf = evoProfile(d.profile);
  evoEnvSet = new Set(d.env || []);
  if (!d.exe) {
    p.append(el('div', 'err', 'evoview.exe not found. Put it in the tools folder next to '
      + 'ACECM, or set viewer_exe in Settings.'));
  }
  const tracks = d.tracks || [], cars = d.cars || [];
  const sel = evoProf;
  // a saved pick that is no longer installed falls back to the first one
  if (!tracks.some(t => t.folder === sel.track)) {
    const imola = tracks.find(t => t.folder === 'imola');
    sel.track = (imola || tracks[0] || {}).folder || '';
    sel.layout = '';
  }
  if (!cars.some(c => c.id === sel.car)) {
    const m4 = cars.find(c => c.id === 'ks_bmw_m4_gt3');
    sel.car = (m4 || cars[0] || {}).id || '';
    sel.livery = ''; sel.setup = '';
  }

  const wrap = el('div', 'drive evo-drive');
  const left = el('div', 'drive-left');
  const carCol = el('div', 'card drive-col');
  const trkCol = el('div', 'card drive-col');
  const goCol = el('div', 'card drive-col drive-go');
  left.append(carCol, trkCol);
  wrap.append(left, goCol);
  p.append(wrap);
  // the grid fills the window under the header, as Play's does (fitDrive)
  const fit = () => {
    if (!wrap.isConnected) { removeEventListener('resize', fit); return; }
    const top = wrap.getBoundingClientRect().top;
    const pad = parseFloat(getComputedStyle(wrap.parentNode).paddingBottom) || 0;
    wrap.style.height = Math.max(440, Math.round(innerHeight - top - pad)) + 'px';
  };
  addEventListener('resize', fit);
  requestAnimationFrame(fit);

  // ---- car ----------------------------------------------------------------
  carCol.append(el('h2', null, 'Car'));
  const carTile = el('div', 'drive-pick');
  const carOpts = el('div', 'evo-grid evo-under');
  carCol.append(carTile, carOpts);
  const livSel = el('select');
  const setSel = el('select');
  const mkf = (label, node, hint) => {
    const l = el('label', 'f');
    l.append(el('span', null, label), node);
    if (hint) l.append(el('div', 'tiny dim evo-hint', hint));
    return l;
  };
  const setHint = el('div', 'tiny dim evo-hint');
  const setField = mkf('Setup', setSel);
  setField.append(setHint);
  carOpts.append(mkf('Livery', livSel), setField);

  function paintCar() {
    const c = cars.find(x => x.id === sel.car);
    evoTile(carTile, c ? evoCarImg(c) : '', c ? c.label : '', c ? c.id : '', () =>
      evoPicker('Car', cars.map(x => ({ key: x.id, img: evoCarImg(x), title: x.label,
        sub: x.ac1 ? 'Assetto Corsa · ' + x.folder : x.id, tag: evoTag(x) })), sel.car, id => {
        sel.car = id; sel.livery = ''; sel.setup = '';
        evoSave(); paintCar();
      }));
    paintLiveries();
    paintSetups();
  }
  function paintLiveries() {
    const id = sel.car;
    livSel.innerHTML = '<option value="">Default</option>';
    livSel.disabled = true;
    if (!id) return;
    // an AC1 car: its skins folders (the first is what it wears by default)
    const ac = cars.find(x => x.id === id && x.ac1);
    if (ac) {
      (ac.skins || []).slice(1).forEach(sk => {
        const o = el('option', null, esc(sk.replace(/_/g, ' ')));
        o.value = sk;
        if (sk === sel.livery) o.selected = true;
        livSel.append(o);
      });
      livSel.disabled = (ac.skins || []).length < 2;
      return;
    }
    const load = liveryCache[id]
      || (liveryCache[id] = api('viewer/liveries?id=' + encodeURIComponent(id)));
    load.then(r => {
      if (sel.car !== id) return;
      const list = (r && r.liveries) || [];
      list.slice(1).forEach(l => {
        const o = el('option', null, esc((l.name || l.stem) + (l.number ? '  #' + l.number : '')));
        o.value = l.stem;
        if (l.stem === sel.livery) o.selected = true;
        livSel.append(o);
      });
      livSel.disabled = list.length < 2;
    });
  }
  livSel.onchange = () => { sel.livery = livSel.value; evoSave(); };
  async function paintSetups() {
    const id = sel.car;
    const c = cars.find(x => x.id === id);
    setSel.innerHTML = '<option value="">Stock setup</option>';
    setHint.textContent = '';
    if (!id) return;
    if (c && c.ac1) {
      setSel.disabled = true;
      setHint.textContent = 'AC1 cars drive on their own data with EVO handling; they have no setup sheet yet';
      return;
    }
    const r = await api('evoview/setups?car=' + encodeURIComponent(id)
      + '&label=' + encodeURIComponent(c ? c.label : ''));
    if (sel.car !== id) return;
    const all = (r && r.setups) || [];
    const mine = all.filter(s => s.fits);
    const byTrack = {};
    mine.forEach(s => { (byTrack[s.track || 'Any track'] = byTrack[s.track || 'Any track'] || []).push(s); });
    Object.keys(byTrack).sort().forEach(t => {
      const g = el('optgroup');
      g.label = t;
      byTrack[t].forEach(s => {
        const o = el('option', null, esc(s.name));
        o.value = s.path;
        if (s.path === sel.setup) o.selected = true;
        g.append(o);
      });
      setSel.append(g);
    });
    setSel.disabled = !d.setups_supported || !mine.length;
    if (!d.setups_supported) {
      setHint.textContent = mine.length
        ? mine.length + ' saved for this car - this evoview cannot load setups yet'
        : 'This evoview cannot load saved setups yet';
    } else if (!mine.length) {
      setHint.textContent = 'No saved setups for this car (Saved Games\\ACE\\Car Setups)';
    }
    if (sel.setup && !mine.some(s => s.path === sel.setup)) { sel.setup = ''; evoSave(); }
  }
  setSel.onchange = () => { sel.setup = setSel.value; evoSave(); };

  // ---- track --------------------------------------------------------------
  trkCol.append(el('h2', null, 'Track'));
  const trkTile = el('div', 'drive-pick');
  const layBox = el('div', 'evo-under');
  trkCol.append(trkTile, layBox);
  function paintTrack() {
    const t = tracks.find(x => x.folder === sel.track);
    const lays = (t && t.layouts) || [];
    if (sel.layout && !lays.some(l => l.id === sel.layout)) sel.layout = '';
    const lay = lays.find(l => l.id === sel.layout) || lays[0];
    evoTile(trkTile, t ? evoTrackImg(t.folder) : '', t ? t.name : '',
      t ? [lay && lays.length > 1 ? lay.label : '', evoKm((lay && lay.length_m) || t.length_m),
           t.folder].filter(Boolean).join(' · ') : '',
      () => evoPicker('Track', tracks.map(x => ({ key: x.folder, img: evoTrackImg(x.folder),
        title: x.name, sub: [x.ac1 ? 'Assetto Corsa' : x.folder, x.layouts.length > 1 ? x.layouts.length + ' layouts' : '',
          evoKm(x.length_m)].filter(Boolean).join(' · '), tag: evoTag(x) })),
        sel.track, f => { sel.track = f; sel.layout = ''; evoSave(); paintTrack(); }));
    layBox.innerHTML = '';
    if (lays.length > 1) {
      const s = el('select');
      lays.forEach((l, i) => {
        const o = el('option', null, esc(l.label + (l.length_m ? '  ·  ' + evoKm(l.length_m) : '')));
        o.value = i === 0 ? '' : l.id;
        if ((sel.layout || '') === o.value) o.selected = true;
        s.append(o);
      });
      s.onchange = () => { sel.layout = s.value; evoSave(); paintTrack(); };
      layBox.append(mkf('Layout', s,
        'Sets where the car starts and the line the test driver follows.'));
    }
  }

  // ---- session + Drive ----------------------------------------------------
  goCol.append(el('h2', null, 'Session'));
  const knobBox = el('div');
  evoKnobs(knobBox, 'drive', { groups: ['Driving', 'Session', 'Upscaler'], noLater: true });
  const more = el('details', 'evo-more');
  more.append(el('summary', null, 'Pits and aids'));
  const moreBox = el('div');
  evoKnobs(moreBox, 'drive', { groups: ['Pits', 'Aids'] });
  more.append(moreBox);
  const goBtn = el('button', 'primary go-btn', 'Drive');
  const status = el('div', 'drive-status tiny dim');
  const acts = el('div', 'row wrap evo-acts');
  const stopBtn = el('button', 'sm', 'Stop evoview');
  const cmdBtn = el('button', 'sm', 'Copy command');
  cmdBtn.title = 'The same launch as a PowerShell line, as the test checklists use';
  acts.append(stopBtn, cmdBtn);
  const logBox = el('pre', 'log evo-log');
  logBox.hidden = true;
  const online = el('div', 'tiny dim evo-hint');
  online.innerHTML = 'Driving with others: <a href="#evoonline">host or join an evoview server</a>.';
  goCol.append(knobBox, more, goBtn, status, acts, logBox, online);
  const dl = d.dlls || {};
  const upNote = () => {
    const u = evoVal('upscaler');
    if (u === 'fsr' && !dl.fsr) {
      return 'FSR is not added yet, so evoview uses TAA. Get AMD’s two FSR files '
        + '(evoview graphics page) and drag them onto this window.';
    }
    if (u === 'dlss' && !dl.dlss) {
      return 'DLSS is not added yet, so evoview uses TAA. Get NVIDIA’s nvngx_dlss.dll '
        + '(evoview graphics page) and drag it onto this window.';
    }
    return '';
  };
  let lastCmd = '';
  cmdBtn.disabled = true;
  cmdBtn.onclick = async () => {
    try { await navigator.clipboard.writeText(lastCmd); toast('Command copied'); }
    catch (e) { toast('Could not copy - it is in the log', true); }
  };

  function paintState(s) {
    s = s || {};
    const busy = s.state === 'starting' || s.state === 'running';
    goBtn.textContent = busy ? 'Driving…' : 'Drive';
    stopBtn.hidden = !busy;
    const lines = {
      starting: `Loading ${s.what || ''}…`,
      running: `Driving ${s.what || ''} · ${s.seconds || 0} s · Esc in evoview quits`,
      exited: s.what ? `Last drive: ${s.what}` : '',
      error: `<b>evoview could not start ${esc(s.what || '')}</b><br>${esc(s.detail || '')}`,
      idle: '',
    };
    status.innerHTML = s.state === 'error' ? lines.error : esc(lines[s.state] || '');
    status.classList.toggle('dim', s.state !== 'error');
    status.style.color = s.state === 'error' ? 'var(--red)' : '';
    const log = (s.log || '').trim();
    logBox.hidden = !log || !(busy || s.state === 'error');
    logBox.textContent = log;
    logBox.scrollTop = logBox.scrollHeight;
    if (!busy && evoPoll) { clearInterval(evoPoll); evoPoll = null; }
    const n = upNote();
    if (n && !busy && s.state !== 'error') status.textContent = n;
  }
  function watch() {
    if (evoPoll) return;
    evoPoll = setInterval(async () => {
      if (_wanted !== 'evodrive') { clearInterval(evoPoll); evoPoll = null; return; }
      paintState(await api('evoview/state'));
    }, 1500);
  }

  async function drive(replace, extra) {
    if (!sel.track || !sel.car) { toast('Pick a track and a car first', true); return; }
    goBtn.disabled = true;
    const r = await api('evoview/launch', { profile: evoProf, env: Object.assign(evoEnv(), extra || {}),
                                            replace: !!replace });
    goBtn.disabled = false;
    if (r && r.busy) {
      if (await ask('evoview is already running (' + (r.error || '') + ').\n\nStop it and start '
                    + 'this drive instead?', 'Restart')) drive(true, extra);
      return;
    }
    if (!r || !r.ok) { paintState({ state: 'error', detail: (r && r.error) || 'launch failed' }); return; }
    lastCmd = r.command || '';
    cmdBtn.disabled = !lastCmd;
    if (r.skipped && r.skipped.length) toast('Left out: ' + r.skipped.join(', '), true);
    paintState({ state: 'starting', what: r.what });
    watch();
  }
  goBtn.onclick = () => drive(false);
  stopBtn.onclick = async () => {
    stopBtn.disabled = true;
    await api('evoview/stop', {});
    stopBtn.disabled = false;
    paintState(await api('evoview/state'));
  };

  paintCar();
  paintTrack();
  paintState(d.state);
  if (d.state && (d.state.state === 'starting' || d.state.state === 'running')) watch();
  // a picked default (first visit) is worth remembering straight away
  evoSave();
}

/* --------------------------------------------------------------- Online -- */
/* evoview's own servers (evonet). Unlike the game's dedicated server they
   run AC1 and EVO tracks and take AC1 and EVO cars. The Online page:
   - Join: servers found on this network (a broadcast the servers answer),
     the ones you saved and the ones you joined lately, each asked for its
     name, track, players and best laps. Pick one, pick a car it allows,
     join. The server sets the track.
   - Host: every server option (track, players, password, time of day and
     speed, allowed cars, message), then a live panel - who is on, their
     laps, kick, message everyone, the address to share.
   Passwords are kept for this visit only, never saved. */
let evoHostPoll = null;
let evoListPoll = null;
const evoOnlinePw = { join: {}, host: '' };
const EVO_TIME_MULTS = [[0, 'Stopped'], [1, 'Real time'], [2, '2x'], [4, '4x'], [8, '8x'], [16, '16x'], [30, '30x']];
const EVO_RATES = [[30, '30 Hz (default)'], [60, '60 Hz (good connections)'], [20, '20 Hz (slow connections)']];

function evoMs(ms) {
  if (!ms) return '–';
  return `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')}.${String(ms % 1000).padStart(3, '0')}`;
}
function evoUpFor(s) {
  s = Math.max(0, Math.round(s || 0));
  if (s < 60) return s + ' s';
  if (s < 3600) return Math.floor(s / 60) + ' min';
  return Math.floor(s / 3600) + ' h ' + Math.floor(s / 60) % 60 + ' min';
}
// a server's track id: AC1 ones carry the layout (ac1:<folder>/<layout>)
function evoSplitTrack(id, layout) {
  id = id || '';
  if (id.startsWith('ac1:') && id.includes('/')) {
    const k = id.indexOf('/');
    return { track: id.slice(0, k), layout: id.slice(k + 1) };
  }
  return { track: id, layout: layout || '' };
}

async function evoOnlinePage() {
  const d = await api('evoview/catalog');
  const p = $('#page');
  p.innerHTML = '';
  if (!d || !d.ok) {
    p.append(el('div', 'err', esc((d && d.error) || 'evoview is not available')));
    return;
  }
  evoProf = evoProfile(d.profile);
  evoEnvSet = new Set(d.env || []);
  const tracks = d.tracks || [], cars = d.cars || [];
  const on = evoProf.online = Object.assign({ saved: [], recent: [], car: '', livery: '', name: '' }, evoProf.online || {});
  if (!on.name && evoProf.knobs.mp_name) on.name = String(evoProf.knobs.mp_name).slice(0, 32);
  // the old Online box kept one address and the host's name/port/max flat
  if (on.addr && !on.recent.includes(on.addr) && !on.saved.some(x => x.addr === on.addr)) on.recent.unshift(on.addr);
  const H = on.host = Object.assign({ name: on.port ? (on.name || '') : '', track: evoProf.track, layout: evoProf.layout || '',
    port: on.port || 9750, max: on.max || 16, tod: '13:00', time_mult: 1, rate: 30, cars: [], motd: '' }, on.host || {});
  if (on.port) on.name = '';
  delete on.addr; delete on.port; delete on.max;
  if (!on.car || !cars.some(c => c.id === on.car)) on.car = evoProf.car || (cars[0] || {}).id || '';
  const carOf = id => cars.find(c => c.id === id);
  const carName = id => { const c = carOf(id); return c ? (c.label || id) : id; };
  const trackInfo = (id, layout) => {
    const t = evoSplitTrack(id, layout);
    const tr = tracks.find(x => x.folder === t.track);
    const lay = tr && (tr.layouts || []).find(l => l.id === t.layout);
    const name = tr ? tr.name + (lay && (tr.layouts || []).length > 1 ? ' – ' + (lay.label || lay.id) : '') : (t.track || '?');
    return { name, installed: !!tr, ac1: t.track.startsWith('ac1:') };
  };
  const inp = (val, ph, type) => {
    const i = el('input');
    i.type = type || 'text';
    i.value = val == null ? '' : val;
    if (ph) i.placeholder = ph;
    return i;
  };
  const mkf = (label, node, hint) => {
    const l = el('label', 'f');
    l.append(el('span', null, esc(label)), node);
    if (hint) l.append(el('div', 'tiny dim evo-hint', esc(hint)));
    return l;
  };
  const selectOf = (opts, val) => {
    const s = el('select');
    opts.forEach(([v, l]) => { const o = el('option', null, esc(l)); o.value = v; s.append(o); });
    s.value = String(val);
    return s;
  };

  const wrap = el('div', 'evo-online-page');
  const joinCard = el('div', 'card');
  const hostCard = el('div', 'card');
  wrap.append(joinCard, hostCard);
  p.append(wrap);

  // ---- join -------------------------------------------------------------
  joinCard.append(el('h2', null, 'Join a server'));
  const nameIn = inp(on.name, 'your Steam name');
  nameIn.maxLength = 32;
  nameIn.oninput = () => { on.name = nameIn.value.trim(); evoSave(); };
  const addrIn = inp('', 'address, e.g. 192.168.1.20 or 31.44.44.53:9750');
  const addBtn = el('button', 'sm', 'Add');
  const scanBtn = el('button', 'sm', 'Search this network');
  const addRow = el('div', 'row wrap evo-acts');
  addRow.append(addrIn, addBtn, scanBtn);
  const list = el('div', 'list evo-srv-list');
  const detail = el('div', 'evo-srv-detail');
  joinCard.append(mkf('Driver name', nameIn, 'What other drivers see in their list and in chat.'),
    el('div', 'tiny dim evo-hint', 'Servers on your network show up by themselves. For one over the internet, '
      + 'add the address the host gives you.'),
    addRow, list, detail);

  // address -> { info (the server's answer), from: lan|saved|recent, busy }
  const rows = new Map();
  let picked = null;
  const label = a => (on.saved.find(x => x.addr === a) || {}).label;
  const keep = (a, from) => {
    const r = rows.get(a) || { addr: a, info: null, from };
    if (from === 'lan' || !r.from) r.from = from;
    rows.set(a, r);
    return r;
  };
  on.saved.forEach(x => keep(x.addr, 'saved'));
  on.recent.forEach(a => keep(a, 'recent'));
  const ask1 = async a => {
    const r = rows.get(a);
    if (!r || r.busy) return;
    r.busy = true;
    const v = await api('evoview/server_info', { addr: a });
    r.busy = false;
    r.info = v || { ok: false, error: 'no answer' };
    paintList();
    if (picked === a && !detail.contains(document.activeElement)) paintDetail();
  };
  const scan = async () => {
    scanBtn.disabled = true;
    scanBtn.textContent = 'Searching…';
    const v = await api('evoview/discover');
    scanBtn.disabled = false;
    scanBtn.textContent = 'Search this network';
    const found = (v && v.servers) || [];
    found.forEach(s => {
      const r = keep(s.addr, 'lan');
      r.lan = s;
      ask1(s.addr);
    });
    paintList();
    return found.length;
  };
  const addAddr = () => {
    let a = addrIn.value.trim().replace(/^evonet:\/\//, '').replace(/\/$/, '');
    if (!/^[A-Za-z0-9.\-\[\]:]+$/.test(a)) { toast('Type the server address, e.g. 192.168.1.20:9750', true); return; }
    if (!/[^:]:\d+$/.test(a) || /^\[[^\]]*\]$/.test(a)) a += ':9750';
    if (!on.saved.some(x => x.addr === a)) on.saved.push({ addr: a, label: '' });
    evoSave();
    keep(a, 'saved');
    addrIn.value = '';
    picked = a;
    ask1(a);
    paintList();
    paintDetail();
  };
  addBtn.onclick = addAddr;
  addrIn.onkeydown = e => { if (e.key === 'Enter') addAddr(); };
  scanBtn.onclick = async () => { if (!await scan()) toast('No evoview servers answered on this network'); };

  function paintList() {
    list.innerHTML = '';
    const order = { lan: 0, saved: 1, recent: 2 };
    const all = [...rows.values()].sort((a, b) => order[a.from] - order[b.from]);
    if (!all.length) {
      list.append(el('div', 'tiny dim evo-empty', 'No servers yet. Search this network, or add an address.'));
      return;
    }
    all.forEach(r => {
      const i = r.info || {};
      const row = el('div', 'evo-srv' + (picked === r.addr ? ' on' : ''));
      const up = i.ok;
      const t = up && i.track ? trackInfo(i.track, i.layout) : null;
      const n = up && Array.isArray(i.players) ? i.players.length : (r.lan ? r.lan.players : null);
      const max = (up && i.max) || (r.lan && r.lan.max);
      const name = (up && !i.old && i.name) || (r.lan && r.lan.name) || label(r.addr) || r.addr;
      const tag = r.from === 'lan' ? (r.lan && r.lan.this_pc ? 'This PC' : 'This network')
        : r.from === 'saved' ? 'Saved' : 'Recent';
      const locked = (up && i.password) || (r.lan && r.lan.password);
      const state = r.busy && !r.info ? 'asking…'
        : up ? [t ? t.name : '', n != null ? `${n}${max ? '/' + max : ''} driving` : '', i.ping_ms != null ? i.ping_ms + ' ms' : '']
            .filter(Boolean).join(', ')
        : r.info ? (r.info.error || 'offline') : '';
      row.innerHTML = `<div class="evo-srv-main"><b>${esc(name)}</b>${locked ? ' <span class="evo-lock" title="Needs a password">&#128274;</span>' : ''}`
        + `<div class="tiny ${up ? 'dim' : 'evo-bad'}">${esc(state)}</div></div>`
        + `<span class="pill ${up ? 'on' : 'off'}">${esc(tag)}</span>`;
      const star = el('button', 'sm evo-star', on.saved.some(x => x.addr === r.addr) ? '★' : '☆');
      star.title = 'Keep this server in the list';
      star.onclick = e => {
        e.stopPropagation();
        const k = on.saved.findIndex(x => x.addr === r.addr);
        if (k >= 0) on.saved.splice(k, 1); else on.saved.push({ addr: r.addr, label: '' });
        evoSave();
        paintList();
      };
      const del = el('button', 'sm evo-star', '×');
      del.title = 'Take it off the list';
      del.onclick = e => {
        e.stopPropagation();
        on.saved = on.saved.filter(x => x.addr !== r.addr);
        on.recent = on.recent.filter(x => x !== r.addr);
        evoSave();
        if (r.from !== 'lan') rows.delete(r.addr);
        if (picked === r.addr) { picked = null; paintDetail(); }
        paintList();
      };
      if (r.from !== 'lan') row.append(star, del);
      row.onclick = () => { picked = r.addr; paintList(); paintDetail(); ask1(r.addr); };
      list.append(row);
    });
  }

  function paintDetail() {
    detail.innerHTML = '';
    const r = picked && rows.get(picked);
    if (!r) return;
    const i = r.info || {};
    detail.append(el('h3', 'evo-sub', esc((i.ok && !i.old && i.name) || label(r.addr) || r.addr)));
    if (!i.ok) {
      detail.append(el('div', 'tiny evo-bad', esc(r.busy ? 'Asking the server…' : (i.error || 'No answer yet'))));
      if (!r.busy) {
        const again = el('button', 'sm', 'Try again');
        again.onclick = () => ask1(r.addr);
        detail.append(again);
      }
      return;
    }
    const t = i.track ? trackInfo(i.track, i.layout) : null;
    const allowed = i.cars || [];
    const facts = el('div', 'evo-facts');
    const fact = (k, v) => { if (v) facts.append(el('div', null, `<span class="dim">${esc(k)}</span> ${v}`)); };
    fact('Address', `<b>${esc(r.addr)}</b>`);
    if (t) fact('Track', esc(t.name) + (t.installed ? '' : ' <span class="evo-bad">(not installed here)</span>'));
    if (i.tod) fact('Time', `${String(Math.floor(i.tod[0] / 60) % 24).padStart(2, '0')}:${String(Math.round(i.tod[0] % 60)).padStart(2, '0')}`
      + (i.tod[1] === 1 ? '' : i.tod[1] === 0 ? ', clock stopped' : `, ${i.tod[1]}x speed`));
    if (!i.old) fact('Cars', allowed.length ? esc(allowed.map(carName).join(', ')) : 'any car');
    if (i.uptime != null) fact('Running for', evoUpFor(i.uptime));
    detail.append(facts);
    if (i.old) detail.append(el('div', 'tiny dim evo-hint', esc(i.note || '')));
    if (i.motd) detail.append(el('div', 'evo-motd', esc(i.motd)));
    const pl = i.players || [];
    if (pl.length) {
      const tb = el('table', 'evo-tbl');
      tb.innerHTML = '<thead><tr><th>Driver</th><th>Car</th><th>Laps</th><th>Best</th></tr></thead><tbody>'
        + pl.map(x => `<tr><td>${esc(x.name)}</td><td>${esc(carName(x.car))}</td><td>${x.laps || 0}</td><td>${evoMs(x.best_ms)}</td></tr>`).join('')
        + '</tbody>';
      detail.append(tb);
    } else if (!i.old) {
      detail.append(el('div', 'tiny dim evo-hint', 'Nobody is driving right now.'));
    }
    const board = i.board || [];
    if (board.length) {
      const b = el('details', 'evo-more');
      b.append(el('summary', null, `Best laps (${board.length})`));
      const tb = el('table', 'evo-tbl');
      tb.innerHTML = '<tbody>' + board.slice(0, 20).map((x, k) =>
        `<tr><td>${k + 1}</td><td>${esc(x.name)}</td><td>${esc(carName(x.car))}</td><td>${evoMs(x.ms)}</td></tr>`).join('') + '</tbody>';
      b.append(tb);
      detail.append(b);
    }
    // what this PC lacks: the host's ACECM offers its mod content (stock
    // content never - everyone has it)
    const lacking = allowed.filter(id => !carOf(id));
    if ((t && !t.installed) || lacking.length) {
      const box = el('div', 'evo-lack');
      box.append(el('div', 'tiny', esc([t && !t.installed ? 'the track (' + t.name + ')' : '',
        lacking.length ? lacking.length + ' of its cars (' + lacking.map(carName).join(', ') + ')' : '']
        .filter(Boolean).join(' and ') + ' not installed here.')));
      const get = el('button', 'sm', 'Get content from the host');
      get.title = 'Downloads the mod cars and track this server runs from the host’s ACECM, if it shares them';
      get.onclick = () => {
        const host = r.addr.replace(/:\d+$/, '').replace(/^\[|\]$/g, '');
        const port = (r.addr.match(/:(\d+)$/) || [])[1] || '9750';
        contentFrom({ server_ip: host }, 'evonet-' + port);
      };
      box.append(get, el('div', 'tiny dim evo-hint', 'Mod content only, from a host running ACECM. '
        + 'Stock Assetto Corsa and EVO content comes from your own games.'));
      detail.append(box);
    }
    // the car: one the server allows and this PC has
    const usable = cars.filter(c => !allowed.length || allowed.includes(c.id));
    if (!usable.length) {
      detail.append(el('div', 'tiny evo-bad evo-hint', 'You have none of the cars this server allows.'));
      return;
    }
    if (!usable.some(c => c.id === on.car)) on.car = usable[0].id;
    const carSel = selectOf(usable.map(c => [c.id, (c.ac1 ? 'AC1 · ' : '') + (c.label || c.id)]), on.car);
    const livSel = el('select');
    const g = el('div', 'evo-grid');
    const livF = mkf('Livery', livSel);
    g.append(mkf('Car', carSel), livF);
    const paintLiv = () => {
      const c = carOf(carSel.value) || {};
      const sk = c.skins || [];
      livSel.innerHTML = '';
      [['', 'Default']].concat(sk.map(x => [x, x])).forEach(([v, l]) => {
        const o = el('option', null, esc(l)); o.value = v; livSel.append(o);
      });
      livSel.value = sk.includes(on.livery) ? on.livery : '';
      livF.style.display = sk.length ? '' : 'none';
    };
    carSel.onchange = () => { on.car = carSel.value; on.livery = ''; paintLiv(); evoSave(); };
    livSel.onchange = () => { on.livery = livSel.value; evoSave(); };
    detail.append(g);
    paintLiv();
    const pw = inp(evoOnlinePw.join[r.addr] || '', 'the server’s password', 'password');
    pw.oninput = () => { evoOnlinePw.join[r.addr] = pw.value; };
    if (i.password) detail.append(mkf('Password', pw));
    const go = el('button', 'primary', 'Join');
    if (i.max && pl.length >= i.max) { go.disabled = true; go.textContent = 'Full'; }
    go.onclick = () => evoJoin(r.addr, i, carSel.value, livSel.value, pw.value);
    detail.append(go);
  }

  async function evoJoin(addr, info, car, livery, pw) {
    if (info.password && !pw) { toast('This server needs a password', true); return; }
    const t = evoSplitTrack(info.track, info.layout);
    const prof = Object.assign({}, evoProf, { car, livery: livery || '', setup: '' });
    if (t.track) { prof.track = t.track; prof.layout = t.layout; }
    delete prof.online;
    const env = Object.assign(evoEnv(['drive']), { EVOVIEW_MP: 'evonet://' + addr });
    if (pw) env.EVOVIEW_MP_PASSWORD = pw;
    if (on.name) env.EVOVIEW_MP_NAME = on.name;
    let res = await api('evoview/launch', { profile: prof, env, no_save: true });
    if (res && res.busy) {
      if (!await ask('evoview is already running (' + (res.error || '') + ').\n\nStop it and join this server?', 'Join')) return;
      res = await api('evoview/launch', { profile: prof, env, no_save: true, replace: true });
    }
    if (!res || !res.ok) { toast((res && res.error) || 'Could not start evoview', true); return; }
    if (res.skipped && res.skipped.length) toast('Left out: ' + res.skipped.join(', '), true);
    toast('Joining ' + ((info && !info.old && info.name) || addr) + '…');
    if (!addr.startsWith('127.0.0.1:')) {
      on.recent = [addr].concat(on.recent.filter(x => x !== addr)).slice(0, 8);
      evoSave();
    }
  }

  // ---- host -------------------------------------------------------------
  hostCard.append(el('h2', null, 'Host a server'));
  const hostForm = el('div');
  const hostLive = el('div');
  hostCard.append(hostForm, hostLive);

  const hname = inp(H.name, 'evoview server');
  hname.maxLength = 48;
  const trackSel = el('select');
  [['Assetto Corsa EVO', tracks.filter(t => !t.ac1)], ['Assetto Corsa', tracks.filter(t => t.ac1)]].forEach(([g, ts]) => {
    if (!ts.length) return;
    const og = el('optgroup'); og.label = g;
    ts.forEach(t => { const o = el('option', null, esc(t.name)); o.value = t.folder; og.append(o); });
    trackSel.append(og);
  });
  if (!tracks.some(t => t.folder === H.track)) H.track = (tracks[0] || {}).folder || '';
  trackSel.value = H.track;
  const laySel = el('select');
  const layF = mkf('Layout', laySel);
  const paintLay = () => {
    const t = tracks.find(x => x.folder === trackSel.value) || {};
    const ls = t.layouts || [];
    laySel.innerHTML = '';
    ls.forEach(l => { const o = el('option', null, esc(l.label || l.id)); o.value = l.id; laySel.append(o); });
    if (!ls.some(l => l.id === H.layout)) H.layout = ls.length ? ls[0].id : '';
    laySel.value = H.layout;
    layF.style.display = ls.length > 1 ? '' : 'none';
  };
  trackSel.onchange = () => { H.track = trackSel.value; H.layout = ''; paintLay(); evoSave(); };
  laySel.onchange = () => { H.layout = laySel.value; evoSave(); };
  paintLay();
  const hport = inp(H.port, '', 'number'); hport.min = 1024; hport.max = 65535;
  const hmax = inp(H.max, '', 'number'); hmax.min = 1; hmax.max = 64;
  const hpw = inp(evoOnlinePw.host, 'leave empty for an open server', 'password');
  const htod = inp(H.tod, '', 'time');
  const hmult = selectOf(EVO_TIME_MULTS, H.time_mult);
  const hrate = selectOf(EVO_RATES, H.rate);
  const hmotd = inp(H.motd, 'shown to every driver who joins');
  hmotd.maxLength = 200;
  hname.oninput = () => { H.name = hname.value; evoSave(); };
  hport.oninput = () => { H.port = +hport.value || 9750; evoSave(); };
  hmax.oninput = () => { H.max = +hmax.value || 16; evoSave(); };
  hpw.oninput = () => { evoOnlinePw.host = hpw.value; };
  htod.oninput = () => { H.tod = htod.value || '13:00'; evoSave(); };
  hmult.onchange = () => { H.time_mult = +hmult.value; evoSave(); };
  hrate.onchange = () => { H.rate = +hrate.value; evoSave(); };
  hmotd.oninput = () => { H.motd = hmotd.value; evoSave(); };
  const grid = el('div', 'evo-grid');
  grid.append(mkf('Server name', hname), mkf('Track', trackSel), layF, mkf('Port', hport, 'TCP and UDP.'),
    mkf('Players', hmax), mkf('Password', hpw, 'Not saved: type it each time.'), mkf('Time of day', htod),
    mkf('Time speed', hmult), mkf('Update rate', hrate, 'How often each car is sent to the others.'));

  // allowed cars
  const anyCar = el('input'); anyCar.type = 'checkbox'; anyCar.checked = !H.cars.length;
  const anyL = el('label', 'chk');
  anyL.append(anyCar, el('span', 'name', 'Any car (untick to choose which)'));
  const carFind = inp('', 'filter cars…');
  const carList = el('div', 'list evo-carlist');
  const carCount = el('div', 'tiny dim evo-hint');
  const carBtns = el('div', 'row wrap evo-acts');
  const allShown = el('button', 'sm', 'Tick shown'), noneBtn = el('button', 'sm', 'Clear');
  carBtns.append(carFind, allShown, noneBtn);
  const carBox = el('div');
  carBox.append(carBtns, carList, carCount);
  const shownCars = () => {
    const q = carFind.value.trim().toLowerCase();
    return cars.filter(c => !q || (c.label || '').toLowerCase().includes(q) || c.id.toLowerCase().includes(q));
  };
  const paintCars = () => {
    carBox.style.display = anyCar.checked ? 'none' : '';
    carList.innerHTML = '';
    shownCars().slice(0, 400).forEach(c => {
      const l = el('label', 'chk');
      const cb = el('input'); cb.type = 'checkbox'; cb.checked = H.cars.includes(c.id);
      cb.onchange = () => {
        H.cars = cb.checked ? H.cars.concat(c.id) : H.cars.filter(x => x !== c.id);
        carCount.textContent = H.cars.length + ' car(s) allowed';
        evoSave();
      };
      l.append(cb, el('span', 'name', esc(c.label || c.id)), el('span', 'id', c.ac1 ? 'AC1' : 'EVO'));
      carList.append(l);
    });
    carCount.textContent = H.cars.length + ' car(s) allowed';
  };
  anyCar.onchange = () => {
    if (anyCar.checked) H.cars = [];
    else if (!H.cars.length && evoProf.car) H.cars = [evoProf.car];
    paintCars(); evoSave();
  };
  carFind.oninput = paintCars;
  allShown.onclick = () => { H.cars = [...new Set(H.cars.concat(shownCars().map(c => c.id)))]; paintCars(); evoSave(); };
  noneBtn.onclick = () => { H.cars = []; paintCars(); evoSave(); };
  paintCars();

  const startBtn = el('button', 'primary', 'Start server');
  const hostNote = el('div', 'tiny dim evo-hint',
    'Windows may ask to let evoview through the firewall the first time: allow it, or nobody else can join. '
    + 'Your router is asked to open the port by itself (UPnP, Settings); if it cannot, forward TCP and UDP on it yourself. '
    + 'Mod cars and tracks the server runs are offered to players who lack them.');
  hostForm.append(grid, el('h3', 'evo-sub', 'Allowed cars'), anyL, carBox, mkf('Welcome message', hmotd), startBtn, hostNote);

  startBtn.onclick = async () => {
    if (!H.track) { toast('Pick a track first', true); return; }
    if (!anyCar.checked && !H.cars.length) { toast('Tick at least one car, or allow any car', true); return; }
    startBtn.disabled = true;
    const r = await api('evoview/host', { track: H.track, layout: H.layout || '', name: hname.value,
      port: +hport.value || 9750, max: +hmax.value || 16, password: hpw.value, tod: H.tod, time_mult: H.time_mult,
      rate: H.rate, cars: anyCar.checked ? [] : H.cars, motd: hmotd.value });
    startBtn.disabled = false;
    if (!r || !r.ok) { toast((r && r.error) || 'Could not start the server', true); return; }
    paintHost(await api('evoview/host_state'));
  };

  function paintHost(st) {
    const hs = st || {};
    const run = !!hs.running;
    hostForm.style.display = run ? 'none' : '';
    hostLive.innerHTML = '';
    if (!run && hs.stopped) hostLive.append(el('div', 'tiny evo-bad evo-hint', 'The server stopped: ' + esc(hs.stopped)));
    if (run) {
      const i = hs.info || {};
      const t = trackInfo(hs.track, i.layout);
      const pl = i.players || [];
      hostLive.append(el('div', 'evo-live-head',
        `<b>${esc(hs.name || '')}</b> <span class="pill on">running</span><div class="tiny dim">${esc(t.name)}, `
        + `${pl.length || hs.players || 0}${i.max ? '/' + i.max : ''} driving, up ${evoUpFor(hs.seconds)}`
        + `${i.password ? ', password' : ''}${(i.cars || []).length ? ', ' + i.cars.length + ' car(s) allowed' : ', any car'}</div>`));
      // the address to give out
      const share = el('div', 'evo-share');
      if (hs.lan) {
        const b = el('button', 'sm', 'Copy');
        b.onclick = () => navigator.clipboard.writeText(hs.lan).then(() => toast('Copied ' + hs.lan));
        const row = el('div', 'row wrap evo-acts');
        row.append(el('span', null, `Address on your network: <b>${esc(hs.lan)}</b>`), b);
        share.append(row);
      }
      // over the internet: UPnP opened the port, or the host forwards it
      const u = hs.upnp;
      if (hs.public && u && u.ok) {
        const b = el('button', 'sm', 'Copy');
        b.onclick = () => navigator.clipboard.writeText(hs.public).then(() => toast('Copied ' + hs.public));
        const row = el('div', 'row wrap evo-acts');
        row.append(el('span', null, `Over the internet: <b>${esc(hs.public)}</b>`), b);
        share.append(row, el('div', 'tiny dim evo-hint', `Your router opened port ${hs.port} by itself (UPnP${u.router ? ', ' + esc(u.router) : ''}). `
          + 'Players on your network find the server under Search this network.'));
      } else if (hs.upnp_wanted && !u) {
        share.append(el('div', 'tiny dim evo-hint', 'Asking your router to open the port (UPnP)…'));
      } else {
        share.append(el('div', 'tiny dim evo-hint', (u && u.error ? `Your router did not open the port by itself: ${esc(u.error)}. ` : '')
          + `For players outside your network, forward TCP and UDP ${hs.port} on your router to this PC and give them `
          + `your public address with port ${hs.port}` + (u && u.external_ip ? ` (<b>${esc(u.external_ip)}:${hs.port}</b>)` : '') + '. '
          + 'Players on your network find the server under Search this network.'));
      }
      if (hs.sharing) {
        share.append(el('div', 'tiny dim evo-hint', 'Players who lack this server’s mod cars or track can download them from you '
          + '(Get content on their Online page). Stock content is never shared.'));
      }
      hostLive.append(share);
      // drivers
      if (pl.length) {
        const tb = el('table', 'evo-tbl');
        tb.innerHTML = '<thead><tr><th>Driver</th><th>Car</th><th>Laps</th><th>Last</th><th>Best</th><th>On for</th><th></th></tr></thead>';
        const body = el('tbody');
        pl.forEach(x => {
          const tr = el('tr');
          tr.innerHTML = `<td>${esc(x.name)}</td><td>${esc(carName(x.car))}</td><td>${x.laps || 0}</td>`
            + `<td>${evoMs(x.last_ms)}</td><td>${evoMs(x.best_ms)}</td><td>${evoUpFor(x.secs)}</td>`;
          const td = el('td');
          const k = el('button', 'sm', 'Kick');
          k.onclick = async () => {
            if (!await ask(`Kick ${x.name}?`, 'Kick')) return;
            const r = await api('evoview/host_admin', { cmd: 'kick', id: x.id });
            if (!r || !r.ok) toast((r && r.error) || 'Could not kick', true);
            paintHost(await api('evoview/host_state'));
          };
          td.append(k); tr.append(td); body.append(tr);
        });
        tb.append(body);
        hostLive.append(tb);
      } else {
        hostLive.append(el('div', 'tiny dim evo-hint', hs.info ? 'Nobody has joined yet.'
          : `${hs.players || 0} driver(s). Update tools\\evoview.exe for the driver list, laps and kick.`));
      }
      const board = i.board || [];
      if (board.length) {
        hostLive.append(el('h3', 'evo-sub', 'Best laps'));
        const tb = el('table', 'evo-tbl');
        tb.innerHTML = '<tbody>' + board.slice(0, 10).map((x, k) =>
          `<tr><td>${k + 1}</td><td>${esc(x.name)}</td><td>${esc(carName(x.car))}</td><td>${evoMs(x.ms)}</td></tr>`).join('') + '</tbody>';
        hostLive.append(tb);
      }
      // message everyone
      const say = inp('', 'message to every driver');
      say.maxLength = 200;
      const sayBtn = el('button', 'sm', 'Send');
      const send = async () => {
        if (!say.value.trim()) return;
        const r = await api('evoview/host_admin', { cmd: 'say', text: say.value.trim() });
        if (!r || !r.ok) { toast((r && r.error) || 'Could not send', true); return; }
        say.value = '';
        toast('Sent');
      };
      sayBtn.onclick = send;
      say.onkeydown = e => { if (e.key === 'Enter') send(); };
      const sayRow = el('div', 'row wrap evo-acts');
      sayRow.append(say, sayBtn);
      hostLive.append(sayRow);
      const meBtn = el('button', 'primary', 'Join my server');
      const stopBtn = el('button', 'sm', 'Stop server');
      meBtn.onclick = () => {
        const allowed = i.cars || [];
        const car = !allowed.length || allowed.includes(on.car) ? on.car : allowed[0];
        evoJoin('127.0.0.1:' + (hs.port || 9750), Object.assign({ track: hs.track }, i), car, on.livery, evoOnlinePw.host);
      };
      stopBtn.onclick = async () => {
        if (pl.length && !await ask(`${pl.length} driver(s) are on. Stop the server?`, 'Stop')) return;
        await api('evoview/host_stop', {});
        paintHost(await api('evoview/host_state'));
      };
      const acts = el('div', 'row wrap evo-acts');
      acts.append(meBtn, stopBtn);
      hostLive.append(acts);
    }
    const log = (hs.log || '').trim();
    if (log && (run || hs.stopped)) {
      const lg = el('details', 'evo-more');
      lg.append(el('summary', null, 'Server log'));
      const pre = el('pre', 'log evo-log');
      pre.textContent = log;
      lg.append(pre);
      if (!run) lg.open = true;
      hostLive.append(lg);
    }
    if (run && !evoHostPoll) {
      evoHostPoll = setInterval(async () => {
        if (_wanted !== 'evoonline' || !hostLive.isConnected) { clearInterval(evoHostPoll); evoHostPoll = null; return; }
        // not while typing a message or reading the log
        if (hostLive.contains(document.activeElement) && document.activeElement.tagName === 'INPUT') return;
        if ([...hostLive.querySelectorAll('details')].some(x => x.open)) return;
        paintHost(await api('evoview/host_state'));
      }, 2500);
    } else if (!run && evoHostPoll) {
      clearInterval(evoHostPoll); evoHostPoll = null;
    }
  }

  paintList();
  paintHost(await api('evoview/host_state'));
  [...rows.keys()].forEach(ask1);
  scan();
  // the list keeps itself fresh while the page is open
  if (evoListPoll) clearInterval(evoListPoll);
  evoListPoll = setInterval(() => {
    if (_wanted !== 'evoonline' || !list.isConnected) { clearInterval(evoListPoll); evoListPoll = null; return; }
    scan();
    [...rows.keys()].forEach(ask1);
  }, 15000);
  evoSave();
}

/* -------------------------------------------------------------- Replays -- */
/* The game's replays (Saved Games\ACE\Replay: Saved, and the recent ones it
   keeps by itself), watched in evoview: `evoview --replay <file> --pkg ...`
   with the Graphics page's settings. The list comes from the file names at
   once; what is inside (track, cars, how long) is read in the background by
   `evoview --replay-info`, a few files at a time, and cached by the backend
   (evoreplay.rs) so each file is only read once. */
const EVO_REPLAY_KEYS = [
  'P play / pause',
  ', and . step back / forward, - and = slower / faster',
  'R back to the start, [ and ] the previous / next car',
  'C changes camera, the mouse orbits the free camera',
  'The bar at the bottom: click to jump anywhere in the replay',
];
let evoRepSel = '';
let evoRepFilter = { q: '', folder: 'all' };

const evoDur = s => {
  s = Math.round(Number(s) || 0);
  if (!s) return '';
  const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60, x = s % 60;
  return h ? `${h} h ${m} min` : m ? `${m} min ${String(x).padStart(2, '0')} s` : `${x} s`;
};
const evoMb = b => (b > 1e9 ? (b / 1e9).toFixed(1) + ' GB' : Math.max(1, Math.round(b / 1e6)) + ' MB');
const EVO_MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
const EVO_MONTH = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August',
                   'September', 'October', 'November', 'December'];
// "2026-11-02 19:24" (from the file name) as a Date, or null
const evoRepDate = r => {
  const m = /^(\d{4})-(\d\d)-(\d\d) (\d\d):(\d\d)$/.exec((r.parsed || {}).date || '');
  return m ? new Date(+m[1], m[2] - 1, +m[3], +m[4], +m[5]) : null;
};
const evoWhen = d => d ? `${d.getDate()} ${EVO_MON[d.getMonth()]} ${d.getFullYear()}, `
  + `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}` : '';
// the list's date headings: Today, Yesterday, then the month
const evoDayGroup = d => {
  if (!d) return 'Undated';
  const day = x => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(new Date()) - day(d)) / 864e5);
  if (diff === 0) return 'Today';
  if (diff === 1) return 'Yesterday';
  return EVO_MONTH[d.getMonth()] + ' ' + d.getFullYear();
};
// a track picture, or a drawn track outline where there is none
function evoTrackThumb(t, cls) {
  const box = el('div', 'evo-rep-thumb ' + (cls || ''));
  const blank = () => {
    box.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 17c-2-3 0-8 4-9s5 2 8 1 4 3 2 6-6 3-9 3-4 1-5-1z"/></svg>';
    box.classList.add('none');
  };
  if (!t || t.missing) { blank(); return box; }
  const img = el('img');
  img.loading = 'lazy';
  img.alt = '';
  img.src = evoTrackImg(t.folder);
  img.onerror = () => { img.remove(); blank(); };
  box.append(img);
  return box;
}

async function evoReplaysPage() {
  const [d, cat] = await Promise.all([api('evoview/replays'), api('evoview/catalog')]);
  const p = $('#page');
  p.innerHTML = '';
  if (!d || !d.ok) {
    p.append(el('div', 'err', esc((d && d.error) || 'Replays are not available')));
    return;
  }
  if (cat && cat.ok) {
    evoProf = evoProfile(cat.profile);
    evoEnvSet = new Set(cat.env || []);
  }
  if (!d.exe) {
    p.append(el('div', 'err', 'evoview.exe not found. Put it in the tools folder next to '
      + 'ACECM, or set viewer_exe in Settings.'));
  }
  const reps = d.replays || [];
  const tracks = (cat && cat.tracks) || d.tracks || [];
  const cars = (cat && cat.cars) || [];
  const carLabel = id => (cars.find(c => c.id === id) || {}).label || id || '';
  const carOf = id => cars.find(c => c.id === id);
  // the track a replay plays on: its own metadata once read, else the name
  // in the file matched against the installed tracks' names
  const trackOf = r => {
    const f = r.info && r.info.track;
    if (f) return tracks.find(t => t.folder === f) || { folder: f, name: (r.parsed || {}).track_name || f, missing: true };
    const n = ((r.parsed || {}).track_name || '').toLowerCase();
    return tracks.find(t => (t.name || '').toLowerCase() === n) || null;
  };

  const wrap = el('div', 'drive evo-drive evo-replays');
  const listCol = el('div', 'card drive-col evo-rep-list');
  const goCol = el('div', 'card drive-col drive-go');
  wrap.append(listCol, goCol);
  p.append(wrap);
  const fit = () => {
    if (!wrap.isConnected) { removeEventListener('resize', fit); return; }
    const top = wrap.getBoundingClientRect().top;
    const pad = parseFloat(getComputedStyle(wrap.parentNode).paddingBottom) || 0;
    wrap.style.height = Math.max(440, Math.round(innerHeight - top - pad)) + 'px';
  };
  addEventListener('resize', fit);
  requestAnimationFrame(fit);

  // ---- the list -------------------------------------------------------------
  const head = el('div', 'row wrap evo-rep-head');
  const search = el('input');
  search.placeholder = 'Filter by track, car or date…';
  search.value = evoRepFilter.q;
  const fsel = el('select');
  [['all', 'All replays'], ['saved', 'Saved'], ['recent', 'Recent (kept by the game)']].forEach(([v, l]) => {
    const o = el('option', null, l);
    o.value = v;
    if (evoRepFilter.folder === v) o.selected = true;
    fsel.append(o);
  });
  const openBtn = el('button', 'sm', 'Open folder');
  openBtn.onclick = () => api('evoview/replay_folder', {});
  head.append(el('h2', 'grow', 'Replays'), fsel, openBtn);
  const list = el('div', 'list drive-list evo-rep-rows');
  const reading = el('div', 'tiny dim evo-rep-reading');
  listCol.append(head, search, reading, list);

  const rowOf = {};
  function rowText(r) {
    const pr = r.parsed || {}, inf = r.info || {};
    const t = trackOf(r);
    const n = (inf.cars || []).length;
    const sub = [evoWhen(evoRepDate(r)), pr.kind,
                 pr.car === 'spectator' ? 'spectating' : carLabel(pr.car),
                 inf.captured ? evoDur(inf.captured) : '',
                 n > 1 ? n + ' cars' : '', evoMb(r.size)].filter(Boolean).join(' · ');
    return { title: (t && t.name) || pr.track_name || r.name, sub, t };
  }
  function paintRow(r) {
    const row = rowOf[r.path];
    if (!row) return;
    const { title, sub, t } = rowText(r);
    row.innerHTML = '';
    const img = evoTrackThumb(t);
    const tx = el('div', 'grow');
    tx.innerHTML = `<div class="name">${esc(title)}</div><div class="tiny dim">${esc(sub)}</div>`;
    row.append(img, tx);
    if (r.folder === 'recent') row.append(el('span', 'pill', 'recent'));
    if (r.info && r.info.ok === false) row.append(el('span', 'pill warn', 'unreadable'));
    else if (t && t.missing) row.append(el('span', 'pill warn', 'track not installed'));
    row.classList.toggle('on', r.path === evoRepSel);
  }
  function paintList() {
    const q = search.value.trim().toLowerCase();
    evoRepFilter = { q: search.value, folder: fsel.value };
    list.innerHTML = '';
    const hits = reps.filter(r => (fsel.value === 'all' || r.folder === fsel.value)
      && (!q || (r.name + ' ' + rowText(r).title + ' ' + rowText(r).sub).toLowerCase().includes(q)));
    if (!reps.length) {
      list.append(el('div', 'empty', 'No replays yet. Save one in the game (the replay screen after '
        + 'a session) and it shows here.'));
      return;
    }
    if (!hits.length) { list.append(el('div', 'empty', 'No matches')); return; }
    let group = null;
    hits.forEach(r => {
      const g = evoDayGroup(evoRepDate(r));
      if (g !== group) {
        group = g;
        list.append(el('div', 'evo-rep-group', esc(g)));
      }
      const row = el('div', 'drive-row');
      rowOf[r.path] = row;
      // only the highlight moves: a repaint would jump the list's scroll
      row.onclick = () => {
        const was = rowOf[evoRepSel];
        if (was) was.classList.remove('on');
        evoRepSel = r.path;
        row.classList.add('on');
        paintSel();
      };
      list.append(row);
      paintRow(r);
    });
    const on = list.querySelector('.on');
    if (on && !q) on.scrollIntoView({ block: 'nearest' });
  }
  search.oninput = paintList;
  fsel.onchange = paintList;

  // ---- the chosen replay ----------------------------------------------------
  goCol.append(el('h2', null, 'Replay'));
  const tile = el('div', 'drive-pick evo-rep-tile');
  const facts = el('div', 'evo-rep-facts');
  const startBox = el('div');
  const knobBox = el('div');
  const goBtn = el('button', 'primary go-btn', 'Watch in evoview');
  const status = el('div', 'drive-status tiny dim');
  const acts = el('div', 'row wrap evo-acts');
  const stopBtn = el('button', 'sm', 'Stop evoview');
  const showBtn = el('button', 'sm', 'Show file');
  acts.append(stopBtn, showBtn);
  const keys = el('details', 'evo-more');
  keys.append(el('summary', null, 'Keys while watching'));
  const kl = el('ul', 'tiny evo-rep-keys');
  EVO_REPLAY_KEYS.forEach(k => kl.append(el('li', null, esc(k))));
  keys.append(kl);
  const logBox = el('pre', 'log evo-log');
  logBox.hidden = true;
  goCol.append(tile, facts, startBox, knobBox, goBtn, status, acts, keys, logBox);
  evoKnobs(knobBox, 'graphics', { groups: ['Upscaler'], noLater: true });
  let startAt = 0;

  function paintSel() {
    const r = reps.find(x => x.path === evoRepSel);
    goBtn.disabled = !r;
    showBtn.disabled = !r;
    facts.innerHTML = '';
    startBox.innerHTML = '';
    if (!r) {
      evoTile(tile, '', 'Pick a replay', 'from the list', () => {});
      tile.title = '';
      return;
    }
    const { title, t } = rowText(r);
    const pr = r.parsed || {}, inf = r.info || {};
    evoTile(tile, t && !t.missing ? evoTrackImg(t.folder) : '', title,
      [evoWhen(evoRepDate(r)), pr.kind].filter(Boolean).join(' · '), () => {});
    tile.title = '';
    const add = (k, v) => { if (v) facts.append(el('div', 'evo-rep-fact', `<span class="dim">${esc(k)}</span> ${esc(v)}`)); };
    add('Recorded with', pr.car === 'spectator' ? 'spectator camera' : carLabel(pr.car || inf.model));
    if (inf.captured) {
      add('Motion recorded', evoDur(inf.captured)
        + (inf.duration && inf.duration > inf.captured + 30 ? ` (the last part of a ${evoDur(inf.duration)} session)` : ''));
    }
    if (inf.cars && inf.cars.length) {
      const count = {};
      inf.cars.forEach(c => { count[c.model] = (count[c.model] || 0) + 1; });
      const line = Object.entries(count).sort((a, b) => b[1] - a[1])
        .map(([m, n]) => (n > 1 ? n + ' × ' : '') + carLabel(m)).join(', ');
      add(inf.cars.length === 1 ? 'Car' : inf.cars.length + ' cars', line);
      const missing = [...new Set(inf.cars.map(c => c.model))].filter(m => cars.length && !carOf(m));
      if (missing.length) add('Not installed', missing.join(', ') + ' (shown with a stand-in)');
    }
    if (t && t.missing) add('Track', `${t.folder} is not installed - evoview cannot play this one`);
    if (inf.ok === false) add('Problem', inf.error || 'evoview could not read this replay');
    add('File', evoMb(r.size) + (r.folder === 'recent' ? ' · recent, the game replaces these' : ''));
    // where to start: the captured motion in steps
    if (inf.captured > 20) {
      const s = el('input');
      s.type = 'range';
      s.min = 0;
      s.max = Math.floor(inf.captured);
      s.step = 1;
      startAt = Math.min(startAt, inf.captured);
      s.value = startAt;
      const lab = el('span');
      const show = () => { lab.textContent = 'Start at ' + (startAt ? evoDur(startAt) : 'the beginning'); };
      s.oninput = () => { startAt = Number(s.value); show(); };
      show();
      const l = el('label', 'f evo-range');
      l.append(lab, s);
      startBox.append(l);
    } else {
      startAt = 0;
    }
    goBtn.disabled = !r || (t && t.missing) || inf.ok === false;
  }

  // ---- evoview's state (shared with Drive: one evoview at a time) ----------
  function paintState(s) {
    s = s || {};
    const busy = s.state === 'starting' || s.state === 'running';
    goBtn.textContent = busy ? 'Watching…' : 'Watch in evoview';
    stopBtn.hidden = !busy;
    const lines = {
      starting: `Loading ${s.what || ''}…`,
      running: `${s.what || 'evoview'} · ${s.seconds || 0} s · Esc in evoview quits`,
      exited: '',
      idle: '',
    };
    if (s.state === 'error') {
      status.innerHTML = `<b>evoview could not start ${esc(s.what || '')}</b><br>${esc(s.detail || '')}`;
      status.style.color = 'var(--red)';
    } else {
      status.textContent = lines[s.state] || '';
      status.style.color = '';
    }
    const log = (s.log || '').trim();
    logBox.hidden = !log || !(busy || s.state === 'error');
    logBox.textContent = log;
    logBox.scrollTop = logBox.scrollHeight;
    if (!busy && evoPoll) { clearInterval(evoPoll); evoPoll = null; }
  }
  function watchState() {
    if (evoPoll) return;
    evoPoll = setInterval(async () => {
      if (_wanted !== 'evoreplays') { clearInterval(evoPoll); evoPoll = null; return; }
      paintState(await api('evoview/state'));
    }, 1500);
  }
  async function play(replace) {
    const r = reps.find(x => x.path === evoRepSel);
    if (!r) return;
    goBtn.disabled = true;
    const res = await api('evoview/replay_play', { path: r.path, time: startAt, env: evoEnv(['graphics']),
                                                    replace: !!replace });
    goBtn.disabled = false;
    if (res && res.busy) {
      if (await ask('evoview is already running (' + (res.error || '') + ').\n\nStop it and '
                    + 'watch this replay instead?', 'Restart')) play(true);
      return;
    }
    if (!res || !res.ok) { paintState({ state: 'error', detail: (res && res.error) || 'launch failed' }); return; }
    if (res.skipped && res.skipped.length) toast('Left out: ' + res.skipped.join(', '), true);
    paintState({ state: 'starting', what: res.what });
    watchState();
  }
  goBtn.onclick = () => play(false);
  stopBtn.onclick = async () => {
    stopBtn.disabled = true;
    await api('evoview/stop', {});
    stopBtn.disabled = false;
    paintState(await api('evoview/state'));
  };
  showBtn.onclick = () => evoRepSel && api('evoview/replay_folder', { path: evoRepSel });

  // ---- read what is inside, a few files at a time, newest first ------------
  async function readInfo() {
    let todo = reps.filter(r => !r.info);
    let done = 0;
    const total = todo.length;
    let tries = 0;
    while (todo.length && wrap.isConnected) {
      // the chosen one first, then in list order. ⚠ Batches by SIZE: four
      // big replays (300-700 MB each) took longer to read than api()'s 12 s.
      todo.sort((a, b) => (b.path === evoRepSel) - (a.path === evoRepSel));
      let n = 0, bytes = 0;
      while (n < todo.length && n < 6 && (n === 0 || bytes + todo[n].size < 300e6)) bytes += todo[n++].size;
      const batch = todo.slice(0, n);
      reading.textContent = `Reading replays… ${done} of ${total}`;
      const res = await api('evoview/replay_info', { paths: batch.map(r => r.path) });
      if (!res || !res.ok) {
        // a timeout still finishes (and caches) on the backend: ask again
        if (res && /timed out/.test(res.error || '') && ++tries < 4) continue;
        reading.textContent = (res && res.error) || 'Could not read the replays';
        return;
      }
      tries = 0;
      todo.splice(0, n);
      batch.forEach(r => {
        r.info = (res.info || {})[r.path] || { ok: false, error: 'not read' };
        paintRow(r);
        if (r.path === evoRepSel) paintSel();
      });
      done += batch.length;
    }
    reading.textContent = '';
  }

  if (!reps.some(r => r.path === evoRepSel)) evoRepSel = (reps[0] || {}).path || '';
  paintList();
  paintSel();
  const st = await api('evoview/state');
  paintState(st);
  if (st && (st.state === 'starting' || st.state === 'running')) watchState();
  readInfo();
}

/* ------------------------------------------------------------- Controls -- */
async function evoControlsPage() {
  const tokens = [...new Set(EVO_ROLES.map(r => r.needs || r.role))].join(',');
  const [c, caps, cfg] = await Promise.all([api('evoview/controls'),
    api('evoview/caps?t=' + encodeURIComponent(tokens)), api('config')]);
  const p = $('#page');
  p.innerHTML = '';
  if (!c || !c.ok) { p.append(el('div', 'err', esc((c && c.error) || 'cannot read the controls'))); return; }
  evoProf = evoProfile(cfg && cfg.evoview);
  evoEnvSet = new Set((caps && caps.env) || []);
  const has = (caps && caps.has) || {};
  const roleOk = r => !!has[r.needs || r.role];
  const binds = c.binds || [];
  const bindOf = role => binds.find(b => b.role === role);
  const devs = c.devices || [];
  const cfgDevs = [...new Set(binds.map(b => b.dev).filter(Boolean))];
  const busy = !!c.drive_running;

  // the game's own button for a role: what evoview falls back to
  const gameOf = r => {
    if (!r.game) return null;
    for (const g of c.game || []) {
      const hit = (g.commands || []).find(x => !x.shift && x.action === r.game[0]
        && (r.game[1] == null || x.payload === r.game[1]));
      if (hit) return { dev: g.device, button: hit.button };
    }
    return null;
  };

  async function wizard(roles, what) {
    if (!await ask('evoview’s wheel setup opens in a console window. Follow its '
      + 'prompts there: for each control, rest then move, pressing Enter each time.\n\n'
      + (roles.length ? 'Only ' + what + ' is asked for; the rest of wheel.cfg is kept.'
                      : 'This walks through every control and replaces wheel.cfg.'),
      'Open setup')) return;
    const r = await api('evoview/wheel_setup', { roles });
    if (r && r.ok) {
      toast('Wheel setup is open in its own window - come back here when it says saved');
      // wheel.cfg changes when the wizard finishes; look again on return
      addEventListener('focus', () => { if (_page === 'evocontrols') evoControlsPage(); }, { once: true });
    }
  }

  // ---- wheel --------------------------------------------------------------
  const wc = el('div', 'card');
  wc.append(el('h2', null, 'Wheel'));
  wc.append(el('div', 'tiny dim', 'evoview reads its own mapping, <code>'
    + esc(c.wheel_cfg) + '</code>, written by its wheel setup. Buttons are DirectInput '
    + 'numbers counted from 0, the same as the game’s controls file.'));
  const dl = el('div', 'evo-devs');
  if (!devs.length) dl.append(el('div', 'tiny dim', 'No game controller is answering right now.'));
  devs.forEach(dv => {
    const used = cfgDevs.some(n => n.toLowerCase() === dv.name.toLowerCase());
    dl.append(el('div', 'evo-dev', `<span class="pill ${used ? 'on' : 'off'}"><i class="dot"></i>`
      + `${used ? 'mapped' : 'connected'}</span> <b>${esc(dv.name)}</b> `
      + `<span class="tiny dim">${dv.axes} axes · ${dv.buttons} buttons · VID ${esc(dv.vid)} PID ${esc(dv.pid)}</span>`));
  });
  cfgDevs.filter(n => !devs.some(dv => dv.name.toLowerCase() === n.toLowerCase())).forEach(n => {
    dl.append(el('div', 'evo-dev', '<span class="pill warn"><i class="dot"></i>not found</span> '
      + `<b>${esc(n)}</b> <span class="tiny dim">in wheel.cfg, not connected</span>`));
  });
  wc.append(dl);
  const wrow = el('div', 'row wrap');
  wrow.style.marginTop = '10px';
  const full = el('button', 'sm primary', c.exists ? 'Run wheel setup again…' : 'Run wheel setup…');
  full.disabled = busy;
  full.onclick = () => wizard([], 'everything');
  wrow.append(full);
  if (busy) wrow.append(el('span', 'tiny dim', 'Stop the drive first: the setup needs the wheel to itself.'));
  wc.append(wrow);
  p.append(wc);

  // ---- bindings -----------------------------------------------------------
  const bc = el('div', 'card');
  bc.append(el('h2', null, 'Bindings'));
  bc.append(el('div', 'tiny dim', 'Detect runs evoview’s setup for that one control. '
    + 'Set enters a button number by hand. A role left empty falls back to the game’s own '
    + 'button where evoview knows one, or to the default shown.'));
  const t = el('table', 'evo-binds');
  t.innerHTML = '<thead><tr><th>Control</th><th>Binding</th><th></th></tr></thead>';
  const tb = el('tbody');
  t.append(tb);
  bc.append(t);
  const later = [];
  let group = null;
  const devChoices = [...new Set([...cfgDevs, ...devs.map(dv => dv.name)])];
  EVO_ROLES.forEach(r => {
    if (!roleOk(r)) { later.push(r); return; }
    if (r.group !== group) {
      group = r.group;
      tb.append(el('tr', 'evo-ghrow', `<td colspan="3">${esc(group)}</td>`));
    }
    const b = bindOf(r.role);
    const g = !b && gameOf(r);
    let what;
    if (b && b.kind === 'axis') {
      what = `axis ${b.axis} <span class="tiny dim">(${b.rest} → ${b.full}) · ${esc(b.dev)}</span>`;
    } else if (b) {
      what = `button ${b.button} <span class="tiny dim">· ${esc(b.dev)}</span>`;
    } else if (g) {
      what = `button ${g.button} <span class="tiny dim">· ${esc(g.dev)} · the game’s</span>`;
    } else {
      what = `<span class="dim">${esc(r.none || 'not bound')}</span>`;
    }
    const tr = el('tr', null, `<td>${esc(r.label)}<div class="tiny dim">${esc(r.role)}</div></td>`
      + `<td>${what}</td>`);
    const td = el('td', 'evo-bact');
    const det = el('button', 'sm', 'Detect');
    det.disabled = busy;
    det.onclick = () => wizard([r.role], r.label);
    td.append(det);
    if (r.kind !== 'axis') {
      const setb = el('button', 'sm', 'Set');
      setb.onclick = () => {
        td.innerHTML = '';
        const n = el('input');
        n.type = 'number'; n.min = 0; n.max = 127;
        n.value = b && b.kind === 'button' ? b.button : (g ? g.button : '');
        n.style.width = '76px';
        const dsel = el('select');
        dsel.style.width = 'auto';
        (devChoices.length ? devChoices : ['']).forEach(name => {
          const o = el('option', null, esc(name || 'no device found'));
          o.value = name;
          if (name === ((b && b.dev) || (g && g.dev))) o.selected = true;
          dsel.append(o);
        });
        const ok = el('button', 'sm primary', 'Save');
        const no = el('button', 'sm', 'Cancel');
        ok.onclick = async () => {
          const res = await api('evoview/bind', { role: r.role, button: Number(n.value), dev: dsel.value });
          if (res && res.ok) { toast(r.label + ': button ' + n.value); evoControlsPage(); }
        };
        no.onclick = () => evoControlsPage();
        td.append(n, dsel, ok, no);
        n.focus();
      };
      td.append(setb);
    }
    if (b) {
      const clr = el('button', 'sm danger', 'Clear');
      clr.onclick = async () => {
        const res = await api('evoview/bind', { role: r.role, clear: true });
        if (res && res.ok) evoControlsPage();
      };
      td.append(clr);
    }
    tr.append(td);
    tb.append(tr);
  });
  if (later.length) {
    const d = el('details', 'evo-later');
    d.append(el('summary', 'tiny', 'Coming with a newer evoview (' + later.length + ')'));
    d.append(el('div', 'tiny dim', later.map(r => esc(r.label)
      + ' <span class="evo-tok">' + esc(r.role) + '</span>').join('<br>')));
    bc.append(d);
  }
  p.append(bc);

  // ---- force feedback -----------------------------------------------------
  const fc = el('div', 'card');
  fc.append(el('h2', null, 'Force feedback'));
  fc.append(el('div', 'tiny dim', 'On top of the game’s own FFB settings, which evoview reads '
    + 'from Saved Games. Strength is the same number Numpad + / − changes in the car.'));
  const boost = c.ffb_boost || 1;
  const lab = el('label', 'f evo-knob');
  const cap = el('span');
  const r = el('input');
  r.type = 'range'; r.min = -1.6; r.max = 1.6; r.step = 0.02;   // log2: x0.33 .. x3
  r.value = Math.log2(boost);
  const shown = () => {
    const v = Math.pow(2, Number(r.value));
    cap.innerHTML = 'Strength <b>×' + v.toFixed(2) + '</b>'
      + (Math.abs(v - 1) < 0.01 ? ' <i class="tiny dim">default</i>' : '');
    return v;
  };
  r.oninput = shown;
  r.onchange = async () => {
    const v = shown();
    const res = await api('evoview/ffb', { boost: Math.round(v * 100) / 100 });
    if (res && res.ok) toast('FFB strength ×' + res.boost);
  };
  r.ondblclick = () => { r.value = 0; r.onchange(); };
  shown();
  lab.append(cap, r);
  const fgrid = el('div', 'evo-grid');
  fgrid.append(lab);
  fc.append(fgrid);
  const fk = el('div');
  evoKnobs(fk, 'controls', { flat: true });
  fc.append(fk);
  fc.append(el('div', 'tiny dim evo-hint', 'Damper, smoothing and invert apply from the next Drive.'));
  p.append(fc);

  // ---- remembered cockpit aids (gfx-controls writes aids.cfg) -------------
  if ((c.aids || []).length) {
    const ac = el('div', 'card');
    ac.append(el('h2', null, 'Cockpit aids per car'));
    ac.append(el('div', 'tiny dim', 'What evoview remembered from your last drive in each car '
      + '(aids.cfg). Change them in the car with the aid buttons or the numpad.'));
    const at = el('table');
    at.innerHTML = '<thead><tr><th>Car</th><th>Brake bias</th><th>TC</th><th>ABS</th></tr></thead>';
    const ab = el('tbody');
    c.aids.forEach(a => ab.append(el('tr', null, `<td>${esc(a.car)}</td><td>${esc(a.bias)} %</td>`
      + `<td>${a.tc === '-1' ? '—' : esc(a.tc)}</td><td>${a.abs === '-1' ? '—' : esc(a.abs)}</td>`)));
    at.append(ab);
    ac.append(at);
    p.append(ac);
  }

  // ---- keyboard -----------------------------------------------------------
  const kc = el('div', 'card');
  kc.append(el('h2', null, 'Keyboard'));
  kc.append(el('div', 'tiny dim', 'evoview’s keys, as this evoview.exe prints them at start '
    + '(F1 prints it in the window outside a drive).'));
  kc.append(evoKeyCard((caps && caps.keys) || ''));
  p.append(kc);

  // ---- the game's own bindings (reference) --------------------------------
  const gc = el('div', 'card');
  gc.append(el('h2', null, 'The game’s bindings'));
  gc.append(el('div', 'tiny dim', 'Read only, from <code>' + esc(c.game_file) + '</code>. '
    + 'Use these numbers to bind the same buttons in evoview.'));
  const gd = el('details');
  // the file lists every controller ever seen; only those with bindings matter
  const gdevs = (c.game || []).filter(g => (g.commands || []).length);
  const n = gdevs.reduce((a, g) => a + g.commands.length, 0);
  gd.append(el('summary', 'tiny', n ? n + ' bindings on ' + gdevs.length + ' device(s)'
                                       : 'No controller bindings found'));
  const gt = el('table');
  gt.innerHTML = '<thead><tr><th>Device</th><th>Button</th><th>Action</th></tr></thead>';
  const gb = el('tbody');
  gdevs.forEach(g => g.commands.forEach(x => {
    const act = (x.name || ('action ' + x.action)).replace(/_/g, ' ')
      + (x.payload ? ' <span class="tiny dim">' + (x.payload === 2 ? 'up' : x.payload === 1 ? 'down' : '#' + x.payload) + '</span>' : '');
    gb.append(el('tr', null, `<td class="tiny">${esc(g.device)}</td><td>${x.button}`
      + `${x.shift ? ' <span class="tiny dim">+ shift</span>' : ''}</td><td>${act}</td>`));
  }));
  gt.append(gb);
  gd.append(gt);
  gc.append(gd);
  p.append(gc);
}

/* render.rs KEYS ("  section  text" + continuation lines) as a two-column
   card, plus the track-drive keys that list does not spell out. */
function evoKeyCard(text) {
  const rows = [];
  (text || '').split('\n').slice(1).forEach(line => {
    const m = line.match(/^ {2}(\S+(?: \S+)?)\s{2,}(.*)$/);
    if (m && !/^\s{4,}/.test(line)) rows.push([m[1], m[2].trim()]);
    else if (line.trim() && rows.length && /^\s{4,}/.test(line)) rows[rows.length - 1][1] += ' ' + line.trim();
    else if (line.trim()) rows.push(['', line.trim()]);
  });
  const box = el('div', 'evo-keys');
  const add = (k, v, extra) => {
    box.append(el('div', 'evo-kk' + (extra ? ' extra' : ''), esc(k)),
               el('div', 'evo-kv', esc(v)));
  };
  if (!rows.length) box.append(el('div', 'tiny dim', 'This evoview.exe carries no key list.'));
  rows.forEach(([k, v]) => add(k, v));
  box.append(el('div', 'evo-ksep tiny dim', 'On a track, also'));
  EVO_KEYS_EXTRA.forEach(([k, v]) => add(k, v, true));
  return box;
}

/* ------------------------------------------------------------- Graphics -- */
async function evoGraphicsPage() {
  const [caps, cfg] = await Promise.all([api('evoview/caps'), api('config')]);
  const p = $('#page');
  p.innerHTML = '';
  if (!caps || !caps.ok) { p.append(el('div', 'err', esc((caps && caps.error) || 'evoview.exe not found'))); return; }
  evoProf = evoProfile(cfg && cfg.evoview);
  evoEnvSet = new Set(caps.env || []);
  const dl = caps.dlls || {};
  const intro = el('div', 'card');
  intro.append(el('h2', null, 'Graphics'));
  intro.append(el('div', 'tiny dim', 'Applied from the next Drive. Sliders show evoview’s '
    + 'own default; double-click one to go back to it. Upscaler DLLs beside evoview.exe: DLSS '
    + (dl.dlss ? 'yes' : 'no') + ', FSR ' + (dl.fsr ? 'yes' : 'no') + '.'));
  p.append(intro);
  p.append(evoFsrCard(dl), evoDlssCard(dl));
  const groups = [...new Set(EVO_KNOBS.filter(k => k.pages.includes('graphics')).map(k => k.group))];
  groups.forEach(g => {
    const c = el('div', 'card');
    c.append(el('h2', null, esc(g)));
    const box = el('div');
    evoKnobs(box, 'graphics', { groups: [g], flat: true });
    c.append(box);
    p.append(c);
  });
}

/* ------------------------------------------------------- upscaler DLLs -- */
/* The vendors' upscaler files are not shipped with ACECM: AMD's two FSR
   DLLs (36 MB) and NVIDIA's nvngx_dlss.dll (its terms keep it out of a GPL
   app). The player gets them from the vendor and drops them anywhere on the
   window - loose, or the zip they came in - or picks them on the evoview
   graphics page. The app keeps only files signed by their maker. */
function evoIsUpscalerDrop(files) {
  return files.length > 0 && files.every(f => {
    const n = f.name || '';
    return /^amd_fidelityfx_.*\.dll$/i.test(n) || /^nvngx_dlss\.dll$/i.test(n)
      || /(fidelityfx|dlss).*\.zip$/i.test(n);
  });
}

async function evoAddDlls(files) {
  const id = dropId();
  const prog = dropProgress();
  const total = files.reduce((n, f) => n + (f.size || 0), 0);
  const before = (await api('evoview/caps') || {}).dlls || {};
  let done = 0;
  prog.show('Adding upscaler files…');
  progClaim('local');
  try {
    for (const f of files) {
      const r = await putFile('/api/drop/part?id=' + encodeURIComponent(id) + '&name=' + encodeURIComponent(f.name), f,
        loaded => prog.set(total ? (done + loaded) / total : 0, `${f.name} - ${mb(done + loaded)} of ${mb(total)}`));
      if (!r.ok) { toast(r.error || 'Upload failed', true); return; }
      done += f.size || 0;
    }
    prog.busy('Checking the signature…', '');
    const r = await api('evoview/add_dlls', { id });
    const errs = (r && r.errors) || [];
    const now = (r && r.dlls) || {};
    const added = (r && r.added) || [];
    const ready = [now.fsr && !before.fsr && 'FSR', now.dlss && !before.dlss && 'DLSS'].filter(Boolean);
    if (ready.length) toast(ready.join(' and ') + ' is ready - pick it under Upscaler');
    else if (added.some(n => /fidelityfx/.test(n)) && !now.fsr) toast('Added ' + added.join(', ') + ' - FSR still needs '
      + (added.some(n => /loader/.test(n)) ? 'amd_fidelityfx_upscaler_vk.dll' : 'amd_fidelityfx_loader_vk.dll'), true);
    else if (added.length) toast('Added ' + added.join(', '));
    if (errs.length) toast(errs.join('; '), true);
    if (_wanted === 'evographics' || _wanted === 'evodrive') go(_wanted);
  } finally {
    prog.hide();
    progRelease('local');
  }
}

/* One card per vendor: what to get, a button to the vendor's page, a picker. */
function evoDllCard(title, have, what, files, page, how) {
  const c = el('div', 'card');
  c.append(el('h2', null, title));
  if (have) {
    c.append(el('div', 'tiny dim', 'Added. Pick it under Upscaler below.'));
    return c;
  }
  c.append(el('div', 'tiny', what + ' needs ' + files + '. Download '
    + (files.includes(' and ') ? 'both' : 'it') + ' from the maker’s page, then drag '
    + (files.includes(' and ') ? 'them' : 'it') + ' onto this window.'));
  const row = el('div', 'row wrap');
  const get = el('button', 'sm primary', 'Open the download page');
  get.onclick = async () => {
    const r = await api(page, {});
    if (!(r && r.ok)) toast('Could not open a browser', true);
  };
  const pick = el('button', 'sm', 'Choose files…');
  const inp = el('input');
  inp.type = 'file';
  inp.multiple = true;
  inp.accept = '.dll,.zip';
  inp.hidden = true;
  inp.onchange = () => { const f = [...inp.files]; inp.value = ''; if (f.length) evoAddDlls(f); };
  pick.onclick = () => inp.click();
  row.append(get, pick, inp);
  c.append(row);
  c.append(el('div', 'tiny dim', how + ' Only files signed by their maker are kept.'));
  return c;
}

function evoFsrCard(dl) {
  return evoDllCard('AMD FSR', dl.fsr, 'FSR (a sharper upscaler for any GPU)',
    '<b>amd_fidelityfx_loader_vk.dll</b> and <b>amd_fidelityfx_upscaler_vk.dll</b> from AMD',
    'evoview/fsr_page', 'On AMD’s page, open each file and use “Download raw file”.');
}

function evoDlssCard(dl) {
  return evoDllCard('NVIDIA DLSS', dl.dlss, 'DLSS (NVIDIA RTX graphics cards only)',
    '<b>nvngx_dlss.dll</b> from NVIDIA',
    'evoview/dlss_page', 'On NVIDIA’s page, open nvngx_dlss.dll and use “Download raw file”.');
}
