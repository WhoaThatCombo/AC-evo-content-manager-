"""Scripted sound sweeps of a converted car next to its AC1 source and stock EVO cars, offline.

  python tools/soundsweep.py --ac1 <ac1 car dir> --conv <dir with master_bank(.strings).bank> --id <converted id>
         --stock <id,id,id> --evo-sfx <unpacked content\\sfx> --out <dir> [--aceconv <aceconv.exe>] [--only scene,...]

Every source is rendered through its own game's FMOD runtime (tools/fmodrender.py script; no audio
device): AC1 events in AC1's fmodstudio64.dll with AC1's parameters and units, the converted and stock
events in EVO's fmodstudio.dll with the game's parameters. Scenes (all sources, same timeline):

  engine_ext / engine_int (21 s; ext 6 m behind, int 1 m): idle 0-3 s, full-throttle sweep idle ->
      limiter 3-11 s, limiter hold 11-13 s (AC1: its limiter event runs; EVO: limiter = 1), lift and
      coast limiter -> idle 13-21 s
  gearbox (15 s, 1 m): up-shifts at 1 .. 6 s, down-shifts at 8 .. 13 s (one a second: AC1 banks pick a
      random sound per shift, so a role level needs several)
  turbo (8 s, 6 m): spool 3000 rpm -> limiter 0-4 s at full throttle, lift at 4 s (blow-off)
  backfire (25 s, 6 m): 12 lifts from full throttle at 80 % of the limiter, at 1, 3 .. 23 s (gas 1 s, lift 1 s;
      backfire multi sounds are random: two lifts read the J8 GTO's 9 dB apart)
  transmission (8 s, 1 m): drivetrain 0 -> 300 km/h on throttle 0-6 s, coast 6-8 s (EVO: the driven wheels' rad/s
      at their tyres.ini radius); the engine scenes drive the same way (150 rad/s at the limiter)
  horn (3 s, 6 m): pressed 0.5-2.0 s

Writes <out>/<id>/<source>_<scene>.wav, <out>/<id>/meta.json (car data, the events used) for
tools/soundstats.py (analysis + sheets)."""
import argparse
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
RENDER = os.path.join(HERE, 'fmodrender.py')
AC1 = os.environ.get('ACECONV_AC1_DIR', r'C:\Program Files (x86)\Steam\steamapps\common\assettocorsa')

ROLE_SLOT = {'turbo': 8, 'backfire': 9, 'gearbox': 12, 'transmission': 13, 'horn': 14}
LIFTS = 12
PART_BANK = {'turbos': 'turbo', 'backfires': 'backfire', 'gearboxes': 'gearbox', 'transmissions': 'transmission', 'horns': 'horn'}


def ini_get(text, sec, key):
    cur = None
    for line in text.splitlines():
        line = line.split(';')[0].strip()
        if line.startswith('[') and ']' in line:
            cur = line[1:line.index(']')].strip().upper()
        elif '=' in line and cur == sec:
            k, v = line.split('=', 1)
            if k.strip().upper() == key:
                try:
                    return float(v.split()[0])
                except (ValueError, IndexError):
                    return None
    return None


def engine_data(aceconv, car):
    r = subprocess.run([aceconv, 'acd', car, 'engine.ini'], capture_output=True, text=True, errors='replace')
    t = r.stdout
    idle = ini_get(t, 'ENGINE_DATA', 'MINIMUM') or 900.0
    lim = ini_get(t, 'ENGINE_DATA', 'LIMITER') or 7000.0
    caps = []
    for n in range(4):
        mb = ini_get(t, 'TURBO_%d' % n, 'MAX_BOOST')
        if mb is None:
            continue
        wg = ini_get(t, 'TURBO_%d' % n, 'WASTEGATE') or 0.0
        caps.append(min(mb, wg) if wg > 0 else mb)
    si = subprocess.run([aceconv, 'acd', car, 'sounds.ini'], capture_output=True, text=True, errors='replace').stdout
    # the driven wheels' radius (the game's drivetrain_speed is their spin in rad/s, AC1's km/h)
    ty = subprocess.run([aceconv, 'acd', car, 'tyres.ini'], capture_output=True, text=True, errors='replace').stdout
    dt = subprocess.run([aceconv, 'acd', car, 'drivetrain.ini'], capture_output=True, text=True, errors='replace').stdout
    idx = int(ini_get(ty, 'COMPOUND_DEFAULT', 'INDEX') or 0)

    def rad(axle):
        v = (ini_get(ty, '%s_%d' % (axle, idx), 'RADIUS') if idx > 0 else None) or ini_get(ty, axle, 'RADIUS')
        return v if v and 0.1 < v < 1.0 else None
    trac = ''
    for line in dt.splitlines():
        q = line.split(';')[0].strip()
        if q.upper().startswith('TYPE') and '=' in q:
            trac = q.split('=', 1)[1].strip().upper()
            break
    rs = {'FWD': [rad('FRONT')], 'RWD': [rad('REAR')], '': [rad('REAR')]}.get(trac, [rad('FRONT'), rad('REAR')])
    rs = [x for x in rs if x] or [x for x in (rad('REAR'),) if x] or [0.32]
    return {'drive_kmh': 3.6 * sum(rs) / len(rs),'idle': max(idle, 600.0), 'limiter': lim, 'boost_cap': max(caps) if caps else 0.0, 'turbos': len(caps),
            'boost_sum': sum(caps), 'backfire_vol_out': ini_get(si, 'BACKFIRE', 'VOLUME_OUT') or 1.0,
            'backfire_minrpm': ini_get(si, 'BACKFIRE', 'MINRPM') or 0.0}


def guids(paths, bank):
    """event leaf -> GUID, for the events the bank holds (GUIDs.txt files in order)."""
    r = subprocess.run([sys.executable, '-I', RENDER, 'list', '--rt', 'ac1', bank], capture_output=True, text=True)
    held = set(l.split()[0].lower() for l in r.stdout.splitlines() if l.startswith('{'))
    m = {}
    for p in paths:
        if p and os.path.isfile(p):
            for line in open(p, encoding='utf-8', errors='replace'):
                q = line.split(None, 1)
                if len(q) == 2 and q[1].startswith('event:/') and q[0].lower() in held:
                    m.setdefault(q[1].strip().rsplit('/', 1)[-1].lower(), q[0])
    return m


def ac1_bank(car):
    sfx = os.path.join(car, 'sfx')
    folder = os.path.basename(os.path.normpath(car)).lower()
    banks = [f for f in os.listdir(sfx) if f.lower().endswith('.bank') and not f.lower().endswith('.strings.bank')]
    banks.sort(key=lambda f: (f.lower()[:-5] != folder, -os.path.getsize(os.path.join(sfx, f))))
    return [os.path.join(sfx, b) for b in banks]


def run(rt, banks, script, out, env):
    js = out[:-4] + '.json'
    json.dump(script, open(js, 'w'), indent=1)
    r = subprocess.run([sys.executable, '-I', RENDER, 'script', '--rt', rt] + banks + ['--script', js, '--out', out], capture_output=True, text=True, env=env)
    os.remove(js)
    if r.returncode:
        return 'ERR ' + (r.stderr.strip().splitlines() or ['?'])[-1][:120]
    return ' '.join(l for l in r.stderr.splitlines() if l.startswith('note'))[:200]


def keys(*pts):
    return [[float(t), float(v)] for t, v in pts]


def step(*pts, eps=0.01):
    """[(t, v)] held values: v from t until the next t."""
    out = []
    for i, (t, v) in enumerate(pts):
        if i:
            out.append([t - eps, pts[i - 1][1]])
        out.append([t, v])
    return [[float(a), float(b)] for a, b in out]


def scenes(d, evo):
    """name -> (secs, listener distance, {role: [(start, stop, sets)]})"""
    idle, lim = d['idle'], d['limiter']
    top = lim * 0.98
    rpm = keys((0, idle), (3, idle), (11, top), (11.01, lim), (13, lim), (13.01, top), (21, idle))
    thr = step((0, 0), (3, 1), (13, 0))
    eng = {'rpms': rpm}
    if evo:
        eng.update({'throttle_position': thr, 'limiter': step((0, 0), (11, 1), (13, 0)), 'ignition': [[0, 2]], 'starter': [[0, 2]],
                    'gear': step((0, 1), (3, 4)), 'torque': step((0, 0), (3, 200), (13, -60)),
                    'drivetrain_speed': keys((0, 0), (3, 0), (11, 150), (13, 150), (21, 0)),
                    'speed': keys((0, 0), (3, 0), (11, 180), (13, 180), (21, 0))})
    else:
        eng['throttle'] = thr
        # the same drive in AC1's units (km/h)
        kmh = d.get('drive_kmh', 1.152)
        eng['drivetrain_speed'] = keys((0, 0), (3, 0), (11, 150 * kmh), (13, 150 * kmh), (21, 0))
        eng['speed'] = keys((0, 0), (3, 0), (11, 180), (13, 180), (21, 0))
    sc = {}
    for side, dist in (('ext', 6.0), ('int', 1.0)):
        inst = {'engine_' + side: [(0, 21, eng)]}
        if not evo:
            inst['limiter'] = [(11, 13, {'decay': [[0, 0]]})]
        sc['engine_' + side] = (21.0, dist, inst)
    mid = lim * 0.6
    shifts = tuple((1.0 + k, 1) for k in range(6)) + tuple((8.0 + k, 0) for k in range(6))
    if evo:
        # the game starts the gearbox event per shift with gear_up / gear_dn pulsed for 0.1 s (a stock
        # gearbox event is not persistent: it stops once its one-shot has played)
        sc['gearbox'] = (15.0, 1.0, {'gearbox': [(t, t + 1.2, {'gear_up': step((0, s), (t + 0.1, 0)), 'gear_dn': step((0, 1 - s), (t + 0.1, 0)),
                                                         'throttle_position': [[0, 0]], 'rpms': [[0, mid]], 'gear': [[0, 4]]}) for t, s in shifts]})
    else:
        sc['gearbox'] = (15.0, 1.0, {'gear_int': [(t, t + 1.2, {'state': [[0, s]]}) for t, s in shifts]})
    trpm = keys((0, 3000), (4, top), (4.5, lim * 0.7), (8, idle))
    tthr = step((0, 1), (4, 0))
    if evo:
        # the game's boost: summed boost / the largest turbo's cap (a twin turbo reaches 2)
        full = d['boost_sum'] / d['boost_cap'] if d['boost_cap'] > 0 else 1.0
        t = {'rpms': trpm, 'throttle_position': tthr, 'boost': keys((0, 0.05 * full), (4, full), (5, 0.0)), 'bov': step((0, 0), (4.0, 1), (4.6, 0)),
             'ignition': [[0, 2]], 'starter': [[0, 2]]}
    else:
        # AC1's boost ends at 1 on every car (Kunos' turbo events all span 0 .. 1, whatever the bar)
        t = {'rpms': trpm, 'throttle': tthr, 'boost': keys((0, 0.05), (4, 1.0), (5, 0.0)), 'bov': keys((0, 0), (4.0, 0), (4.01, 1), (5, 0)),
             'bov_decay': keys((0, 0), (4, 0), (5, 1))}
    sc['turbo'] = (8.0, 6.0, {'turbo': [(0, 8, t)]})
    # (above sounds.ini's MINRPM: AC1 pops only there)
    brpm = [[0, min(max(lim * 0.8, d.get('backfire_minrpm', 0.0) + 200), lim)]]
    if evo:
        b = {'rpms': brpm, 'throttle_position': step(*[(k, 1 - k % 2) for k in range(2 * LIFTS + 1)]),
             'backfire_type': step(*[(k, k % 2) for k in range(2 * LIFTS + 1)]),
             'ignition': [[0, 2]], 'starter': [[0, 2]]}
        sc['backfire'] = (2.0 * LIFTS + 1, 6.0, {'backfire': [(0, 2.0 * LIFTS + 1, b)]})
    else:
        # AC1 plays its exterior backfire at sounds.ini VOLUME_OUT
        bv = d.get('backfire_vol_out', 1.0)
        sc['backfire'] = (2.0 * LIFTS + 1, 6.0, {'backfire_ext': [(2 * k + 1, 2 * k + 2, {'throttle': [[0, 0]], 'rpms': brpm, '@volume': bv}) for k in range(LIFTS)]})
    # drivetrain: AC1 km/h (0 .. 350 on Kunos' events), EVO the driven wheels' rad/s (their radius from tyres.ini)
    if evo:
        kmh = d.get('drive_kmh', 1.152)
        tr = {'drivetrain_speed': keys((0, 0), (6, 300 / kmh), (8, 230 / kmh)), 'throttle_position': step((0, 1), (6, 0)), 'rpms': keys((0, idle), (6, top), (8, lim * 0.75)),
              'torque': step((0, 200), (6, -60)), 'gear': [[0, 5]], 'ignition': [[0, 2]], 'starter': [[0, 2]]}
    else:
        tr = {'drivetrain_speed': keys((0, 0), (6, 300), (8, 230)), 'throttle': step((0, 1), (6, 0))}
    sc['transmission'] = (8.0, 1.0, {'transmission': [(0, 8, tr)]})
    if evo:
        sc['horn'] = (3.0, 6.0, {'horn': [(0, 3, {'horn_sound': step((0, 0), (0.5, 1), (2.0, 0))})]})
    else:
        sc['horn'] = (3.0, 6.0, {'horn': [(0.5, 2.0, {})]})
    return sc


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--ac1', required=True)
    ap.add_argument('--conv')
    ap.add_argument('--id', required=True)
    ap.add_argument('--stock', default='')
    ap.add_argument('--evo-sfx', required=True)
    ap.add_argument('--out', required=True)
    ap.add_argument('--tag', default='conv', help='name of the converted source in the file names')
    ap.add_argument('--aceconv', default='aceconv')
    ap.add_argument('--only', default='')
    ap.add_argument('--sources', default='ac1,conv,stock')
    a = ap.parse_args()
    d = os.path.join(a.out, a.id)
    os.makedirs(d, exist_ok=True)
    car = os.path.normpath(a.ac1)
    data = engine_data(a.aceconv, car)
    sfx = a.evo_sfx
    game = [os.path.join(sfx, 'master_bank.strings.bank'), os.path.join(sfx, 'master_bank.bank')]
    slots_tsv = os.path.join(os.path.dirname(os.path.abspath(a.out)), 'stock_slots.tsv')
    slots = {}
    if os.path.isfile(slots_tsv):
        for line in open(slots_tsv):
            c, ty, ev, bk = line.rstrip('\n').split('\t')
            slots.setdefault(c, {})[int(ty)] = ev
    env = dict(os.environ)
    meta = {'car': car, 'id': a.id, 'data': data, 'stock': [s for s in a.stock.split(',') if s], 'renders': {}}
    mp = os.path.join(d, 'meta.json')
    if os.path.isfile(mp):
        old = json.load(open(mp))
        meta['renders'] = old.get('renders', {})
    only = set(x for x in a.only.split(',') if x)
    srcs = set(a.sources.split(','))
    # AC1
    if 'ac1' in srcs:
        # as the converter: the first bank (<car>.bank, then by size) whose events GUIDs.txt names
        gt = [os.path.join(car, 'sfx', 'GUIDs.txt'), os.path.join(AC1, 'content', 'sfx', 'GUIDs.txt')]
        for cb in ac1_bank(car):
            names = guids(gt, cb)
            if names:
                break
        banks = [os.path.join(AC1, 'content', 'sfx', 'common.strings.bank'), os.path.join(AC1, 'content', 'sfx', 'common.bank'), cb]
        meta['ac1_events'] = names
        for name, (secs, dist, inst) in scenes(data, False).items():
            if only and name not in only:
                continue
            ins = []
            for leaf, lst in inst.items():
                if leaf not in names:
                    continue
                for (t0, t1, sets) in lst:
                    sets = dict(sets)
                    vol = sets.pop('@volume', 1.0)
                    ins.append({'event': names[leaf], 'pos': [0, 0, dist], 'start': t0, 'stop': t1, 'sets': sets, 'leaf': leaf, 'volume': vol})
            key = 'ac1_' + name
            if not ins:
                meta['renders'][key] = 'absent'
                continue
            out = os.path.join(d, key + '.wav')
            meta['renders'][key] = run('ac1', banks, {'secs': secs, 'instances': ins}, out, env)
            print(key, meta['renders'][key])
    evo_srcs = []
    if a.conv and 'conv' in srcs:
        evo_srcs.append((a.tag, game + [os.path.join(a.conv, 'master_bank.strings.bank'), os.path.join(a.conv, 'master_bank.bank')],
                         {r: 'event:/evo_cars/%s/%s' % (a.id, r) for r in ['engine_ext', 'engine_int'] + list(ROLE_SLOT)}))
    if 'stock' in srcs:
        for s in meta['stock']:
            sl = slots.get(s, {})
            ev = {'engine_ext': 'event:/evo_cars/%s/engine_ext' % s, 'engine_int': 'event:/evo_cars/%s/engine_int' % s}
            bks = set()
            for r, ty in ROLE_SLOT.items():
                if ty in sl and not sl[ty].endswith('_none'):
                    ev[r] = sl[ty]
                    part = sl[ty].split('/')[2]
                    bks.add(PART_BANK.get(part, part))
            evo_srcs.append(('stock_' + s, game + [os.path.join(sfx, s + '.bank')] + [os.path.join(sfx, b + '.bank') for b in sorted(bks)], ev))
    for tag, banks, evs in evo_srcs:
        for name, (secs, dist, inst) in scenes(data, True).items():
            if only and name not in only:
                continue
            ins = []
            for role, lst in inst.items():
                if role not in evs:
                    continue
                for (t0, t1, sets) in lst:
                    ins.append({'event': evs[role], 'pos': [0, 0, dist], 'start': t0, 'stop': t1, 'sets': sets, 'leaf': role})
            key = '%s_%s' % (tag, name)
            if not ins:
                meta['renders'][key] = 'absent'
                continue
            out = os.path.join(d, key + '.wav')
            meta['renders'][key] = run('evo', banks, {'secs': secs, 'instances': ins}, out, env)
            print(key, meta['renders'][key])
    json.dump(meta, open(mp, 'w'), indent=1)


if __name__ == '__main__':
    main()
