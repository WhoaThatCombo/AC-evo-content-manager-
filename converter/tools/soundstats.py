"""Analysis + contact sheets for tools/soundsweep.py renders.

  python tools/soundstats.py <sweep out dir> <car id>... [--sheets <dir>] [--tsv <file>] [--label <before|after|...>]

Per render and segment: RMS (dBFS), loudness (BS.1770 K-weighted, ungated, LUFS), peak (dBFS) and
clipped samples, dropouts (50 ms windows more than 20 dB under the segment median, or under -70 dBFS,
where the source has sound), spectral centroid. Converted vs AC1 on the engine and transmission scenes: pitch offset
per frame = the lag (semitones) that best aligns the log-frequency spectra (1/8 semitone bins,
40 Hz .. 4 kHz), median and the share of frames off by more than 0.5 semitone. Sheets: one PNG per
car (engine spectrograms with the rpm trace, envelopes of every scene and source)."""
import argparse
import json
import os
import struct

import numpy as np
from scipy import signal

RATE = 48000
SEGS = {
    'engine_ext': [('idle', 0.5, 3.0), ('on_lo', 3.0, 5.67), ('on_mid', 5.67, 8.33), ('on_hi', 8.33, 11.0), ('limiter', 11.0, 13.0),
                   ('off_hi', 13.0, 15.67), ('off_mid', 15.67, 18.33), ('off_lo', 18.33, 21.0)],
    'gearbox': [('up', 0.9, 7.0), ('down', 7.9, 14.5)],
    'turbo': [('spool', 0.0, 4.0), ('blowoff', 4.0, 5.0), ('after', 5.0, 8.0)],
    # (a lift's pop can sound some 40 ms before its scripted time: the windows open 0.3 s early)
    'backfire': [('lift%d' % (k + 1), 2.0 * k + 0.7, 2.0 * k + 2) for k in range(12)] + [('gas', 0.0, 0.6)],
    'transmission': [('on', 0.5, 6.0), ('coast', 6.0, 8.0)],
    'horn': [('held', 0.6, 2.0), ('after', 2.3, 3.0)],
}
SEGS['engine_int'] = SEGS['engine_ext']
SCENES = ['engine_ext', 'engine_int', 'gearbox', 'turbo', 'backfire', 'transmission', 'horn']


def load(p):
    """16-bit PCM or 32-bit float WAV (fmodrender writes AC1 renders as float: they may pass full scale)."""
    b = open(p, 'rb').read()
    q, fmt = 12, None
    while q + 8 <= len(b):
        cid, n = b[q:q + 4], struct.unpack_from('<I', b, q + 4)[0]
        if cid == b'fmt ':
            fmt = struct.unpack_from('<HHIIHH', b, q + 8)
        if cid == b'data' and fmt:
            n = min(n, len(b) - q - 8)
            d = b[q + 8:q + 8 + n - n % fmt[4]]
            x = np.frombuffer(d, '<i2').astype(np.float64) / 32768 if fmt[5] == 16 else np.frombuffer(d, '<f4').astype(np.float64)
            return x.reshape(-1, fmt[1])
        q += 8 + n + (n & 1)
    raise ValueError('no WAV data: ' + p)


def kweight(x):
    # BS.1770 pre-filter + RLB at 48 kHz
    b1, a1 = [1.53512485958697, -2.69169618940638, 1.19839281085285], [1.0, -1.69065929318241, 0.73248077421585]
    b2, a2 = [1.0, -2.0, 1.0], [1.0, -1.99004745483398, 0.99007225036621]
    return signal.lfilter(b2, a2, signal.lfilter(b1, a1, x, axis=0), axis=0)


def db(v):
    return 10 * np.log10(v + 1e-20)


def seg_stats(x, k, t0, t1):
    a, b = int(t0 * RATE), min(int(t1 * RATE), len(x))
    s, ks = x[a:b], k[a:b]
    if len(s) < 100:
        return None
    m = s.mean(1)
    rms = db((s ** 2).mean())
    lufs = -0.691 + db((ks ** 2).mean(0).sum())
    peak = 20 * np.log10(np.abs(s).max() + 1e-12)
    clip = int((np.abs(s) >= 0.999).sum())
    hop = RATE // 20
    env = np.array([db((m[i:i + hop] ** 2).mean()) for i in range(0, len(m) - hop + 1, hop)])
    med = np.median(env) if len(env) else -200
    drop = int(((env < med - 20) | (env < -70)).sum()) if med > -60 else 0
    f = np.abs(np.fft.rfft(m * np.hanning(len(m))))
    fr = np.fft.rfftfreq(len(m), 1 / RATE)
    cent = float((f * fr).sum() / (f.sum() + 1e-12))
    return {'rms': rms, 'lufs': lufs, 'peak': peak, 'clip': clip, 'drop': drop, 'cent': cent}


def logspec(m, nfft=8192, hop=2048):
    f, t, z = signal.stft(m, RATE, nperseg=nfft, noverlap=nfft - hop, boundary=None)
    p = np.abs(z) ** 2
    lo, hi, per = 40.0, 4000.0, 96  # 1/8 semitone
    edges = lo * 2 ** (np.arange(int(np.log2(hi / lo) * per) + 1) / per)
    idx = np.searchsorted(f, edges)
    out = np.array([p[idx[i]:max(idx[i + 1], idx[i] + 1)].mean(0) for i in range(len(edges) - 1)])
    return t, db(out)


def pitch_lag(a, b, t0, t1):
    """Semitones b is above a, per frame (frames inside [t0, t1] where both sound)."""
    ta, la = logspec(a.mean(1))
    tb, lb = logspec(b.mean(1))
    n = min(la.shape[1], lb.shape[1])
    lags = []
    for j in range(n):
        if not (t0 <= ta[j] <= t1):
            continue
        u, v = la[:, j], lb[:, j]
        if u.max() < -90 or v.max() < -90:
            continue
        u = np.maximum(u - u.max() + 60, 0)
        v = np.maximum(v - v.max() + 60, 0)
        u, v = u - u.mean(), v - v.mean()
        best, bl = -1e30, 0
        for L in range(-96 * 7 // 12 * 2, 96 * 7 // 12 * 2 + 1):  # +-14 semitones... in 1/8 st steps
            if L >= 0:
                c = (u[:len(u) - L] * v[L:]).sum()
            else:
                c = (u[-L:] * v[:len(v) + L]).sum()
            if c > best:
                best, bl = c, L
        lags.append(bl / 8.0)
    return np.array(lags)


def analyse(d, cid):
    meta = json.load(open(os.path.join(d, cid, 'meta.json')))
    srcs = ['ac1', 'conv'] + ['stock_' + s for s in meta['stock']]
    srcs += sorted({k.rsplit('_engine_ext', 1)[0] for k in os.listdir(os.path.join(d, cid)) if k.endswith('_engine_ext.wav')} - set(srcs))
    rows = []
    wavs = {}
    for src in srcs:
        for sc in SCENES:
            p = os.path.join(d, cid, '%s_%s.wav' % (src, sc))
            st = meta['renders'].get('%s_%s' % (src, sc), '')
            if not os.path.isfile(p) or st.startswith('ERR') or st == 'absent':
                rows.append({'car': cid, 'src': src, 'scene': sc, 'seg': '-', 'status': 'absent' if st in ('', 'absent') else st[:60]})
                continue
            x = load(p)
            wavs[(src, sc)] = x
            k = kweight(x)
            for name, t0, t1 in SEGS[sc]:
                s = seg_stats(x, k, t0, t1)
                if s:
                    rows.append(dict(car=cid, src=src, scene=sc, seg=name, status='ok', **s))
    # pitch: converted (and other EVO sources) vs AC1, engine scenes, sweeps only
    for sc in ('engine_ext', 'engine_int', 'transmission'):
        if ('ac1', sc) not in wavs:
            continue
        for src in srcs:
            if src == 'ac1' or src.startswith('stock') or (src, sc) not in wavs:
                continue
            for seg, t0, t1 in ((('on', 1.0, 6.0),) if sc == 'transmission' else (('on', 3.3, 10.8), ('off', 13.3, 20.8), ('idle', 0.5, 3.0))):
                lg = pitch_lag(wavs[('ac1', sc)], wavs[(src, sc)], t0, t1)
                if len(lg):
                    rows.append({'car': cid, 'src': src, 'scene': sc, 'seg': 'pitch_' + seg, 'status': 'ok', 'lag_med': float(np.median(lg)),
                                 'lag_bad': float((np.abs(lg) > 0.5).mean() * 100), 'n': len(lg)})
    return meta, srcs, wavs, rows


def sheet(meta, srcs, wavs, rows, path):
    import matplotlib
    matplotlib.use('Agg')
    import matplotlib.pyplot as plt
    cid = meta['id']
    d = meta['data']
    eng_srcs = [s for s in srcs if (s, 'engine_ext') in wavs or (s, 'engine_int') in wavs]
    nr = len(eng_srcs)
    fig = plt.figure(figsize=(22, 3.0 * nr + 6))
    gs = fig.add_gridspec(nr + 2, 4, height_ratios=[3] * nr + [2.6, 2.6])
    idle, lim = d['idle'], d['limiter']
    tt = np.linspace(0, 21, 400)
    rpm = np.interp(tt, [0, 3, 11, 11.01, 13, 13.01, 21], [idle, idle, lim * 0.98, lim, lim, lim * 0.98, idle])
    for i, src in enumerate(eng_srcs):
        for j, sc in enumerate(('engine_ext', 'engine_int')):
            ax = fig.add_subplot(gs[i, j * 2:j * 2 + 2])
            if (src, sc) in wavs:
                m = wavs[(src, sc)].mean(1)
                f, t, z = signal.stft(m, RATE, nperseg=4096, noverlap=4096 - 1024, boundary=None)
                p = 20 * np.log10(np.abs(z) + 1e-9)
                sel = f <= 3000
                ax.pcolormesh(t, f[sel], p[sel], vmin=p.max() - 80, vmax=p.max(), shading='auto', cmap='magma')
                ax2 = ax.twinx()
                ax2.plot(tt, rpm, color='cyan', lw=0.8, alpha=0.7)
                ax2.set_ylim(0, lim * 1.05)
                ax2.set_yticks([])
                r = [x for x in rows if x['src'] == src and x['scene'] == sc and x['seg'] in ('on_mid', 'idle', 'off_mid', 'limiter') and x['status'] == 'ok']
                lab = ' '.join('%s %.1f' % (x['seg'], x['lufs']) for x in r)
                pr = [x for x in rows if x['src'] == src and x['scene'] == sc and x['seg'] == 'pitch_on']
                if pr:
                    lab += '  | pitch vs AC1 %+.2f st (%.0f%% off)' % (pr[0]['lag_med'], pr[0]['lag_bad'])
                ax.set_title('%s %s   LUFS %s' % (src, sc, lab), fontsize=8)
            else:
                ax.set_title('%s %s: none' % (src, sc), fontsize=8)
            ax.tick_params(labelsize=6)
    cols = plt.rcParams['axes.prop_cycle'].by_key()['color']
    for k, sc in enumerate(['engine_ext', 'engine_int', 'gearbox', 'turbo', 'backfire', 'transmission', 'horn']):
        ax = fig.add_subplot(gs[nr + k // 4, k % 4])
        for c, src in enumerate(srcs):
            if (src, sc) not in wavs:
                continue
            m = wavs[(src, sc)].mean(1)
            hop = RATE // 50
            env = [10 * np.log10((m[i:i + hop] ** 2).mean() + 1e-12) for i in range(0, len(m) - hop, hop)]
            ax.plot(np.arange(len(env)) / 50, env, lw=0.9, color=cols[c % len(cols)], label=src)
        ax.set_ylim(-80, 0)
        ax.set_title(sc + ' envelope (dBFS)', fontsize=8)
        ax.tick_params(labelsize=6)
        ax.grid(alpha=0.3)
        if k == 0:
            ax.legend(fontsize=6)
    fig.suptitle('%s  (idle %.0f, limiter %.0f, boost cap %.2f bar x %d)' % (cid, idle, lim, d['boost_cap'], d['turbos']), fontsize=11)
    fig.tight_layout()
    fig.savefig(path, dpi=70)
    plt.close(fig)


COLS = ['car', 'src', 'scene', 'seg', 'status', 'rms', 'lufs', 'peak', 'clip', 'drop', 'cent', 'lag_med', 'lag_bad', 'n']


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('dir')
    ap.add_argument('ids', nargs='+')
    ap.add_argument('--sheets')
    ap.add_argument('--tsv')
    ap.add_argument('--label', default='')
    a = ap.parse_args()
    allrows = []
    for cid in a.ids:
        meta, srcs, wavs, rows = analyse(a.dir, cid)
        for r in rows:
            r['label'] = a.label
        allrows += rows
        if a.sheets:
            os.makedirs(a.sheets, exist_ok=True)
            sheet(meta, srcs, wavs, rows, os.path.join(a.sheets, '%s%s.png' % (cid, ('_' + a.label) if a.label else '')))
    cols = ['label'] + COLS
    lines = []
    for r in allrows:
        lines.append('\t'.join(('%.2f' % r[c]) if isinstance(r.get(c), float) else str(r.get(c, '')) for c in cols))
    if a.tsv:
        new = not os.path.isfile(a.tsv)
        with open(a.tsv, 'a', encoding='utf-8') as f:
            if new:
                f.write('\t'.join(cols) + '\n')
            f.write('\n'.join(lines) + '\n')
    else:
        print('\t'.join(cols))
        print('\n'.join(lines))


if __name__ == '__main__':
    main()
