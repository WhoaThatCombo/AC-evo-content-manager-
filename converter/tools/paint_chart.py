"""The colour chart behind `car::materials::shown`: how AC1 shows its paints.

For every skin of every unprotected AC1 car: the paint's own colour (diffuse x
detail over the main paint's surface, the most common one) against the hue in
the skin's preview.jpg. Prints, per 20 degrees of hue, how far the preview is
from the raw colour and from `shown` with the paint's own ksAmbient / ksDiffuse.

python tools/paint_chart.py ["<AC1>/content/cars"] [name filter]      (numpy, Pillow; ~20 min for 400 cars)
"""
import io
import os
import re
import struct
import sys

import numpy as np
from PIL import Image

CARS = sys.argv[1] if len(sys.argv) > 1 and sys.argv[1] else r'C:\Program Files (x86)\Steam\steamapps\common\assettocorsa\content\cars'
FILTER = re.compile(sys.argv[2] if len(sys.argv) > 2 else '.')


def lin(s):
    s = np.asarray(s, float)
    return np.where(s <= .04045, s / 12.92, ((s + .055) / 1.055) ** 2.4)


def srgb(v):
    v = np.maximum(np.asarray(v, float), 0)
    return np.where(v <= .0031308, v * 12.92, 1.055 * np.maximum(v, 1e-9) ** (1 / 2.4) - .055)


def hsv(a):
    a = np.asarray(a, float)
    r, g, b = a[..., 0], a[..., 1], a[..., 2]
    hi, d = a.max(-1), a.max(-1) - a.min(-1) + 1e-9
    h = np.where(hi == r, (g - b) / d % 6, np.where(hi == g, (b - r) / d + 2, (r - g) / d + 4)) * 60
    return h, d / (hi + 1e-9), hi


class Kn5:
    def __init__(self, path):
        self.b, self.o = open(path, 'rb').read(), 6
        if self.b[:6] != b'sc6969' or b'__AC_SHADERS_PATCH_KN5ENC' in self.b[:65536] + self.b[-65536:]:
            raise ValueError('protected')
        if self.i() > 5:
            self.i()
        self.tex, self.mats, self.meshes = {}, [], []
        for _ in range(self.i()):
            if self.i():
                n = self.s()
                self.tex[n.lower()] = self.take(self.i())
        for _ in range(self.i()):
            m = {'name': self.s(), 'shader': self.s(), 'p': {}, 't': {}}
            self.o += 6
            for _ in range(self.i()):
                n = self.s()
                m['p'][n] = struct.unpack('<f', self.take(40)[:4])[0]
            for _ in range(self.i()):
                n = self.s()
                self.i()
                m['t'][n] = self.s()
            self.mats.append(m)
        self.node(True)

    def take(self, n):
        self.o += n
        return self.b[self.o - n:self.o]

    def i(self):
        return struct.unpack('<i', self.take(4))[0]

    def s(self):
        return self.take(self.i()).decode('latin1')

    def node(self, on):
        ty, _, kids = self.i(), self.s(), self.i()
        on = self.take(1)[0] != 0 and on
        if ty == 1:
            self.o += 64
        elif ty in (2, 3):
            shown = self.take(3)[1] and on
            if ty == 3:
                for _ in range(self.i()):
                    self.s()
                    self.o += 64
            n, st = self.i(), 19 if ty == 3 else 11
            v = np.frombuffer(self.take(n * st * 4), '<f4').reshape(n, st)
            ix = np.frombuffer(self.take(self.i() * 2), '<u2').reshape(-1, 3)
            mat = self.i()
            self.o += 12 + (17 if ty == 2 else 0)
            if shown and len(ix):
                self.meshes.append((mat, v[:, :3], v[:, 6:8], ix))
        for _ in range(kids):
            self.node(on)


def pixels(b, side):
    im = Image.open(io.BytesIO(b)).convert('RGBA')
    im.thumbnail((side, side), Image.NEAREST)
    return np.asarray(im) / 255


def paint(k):
    """(material, uv, area) of the paint with the most surface"""
    best = None
    for i, m in enumerate(k.mats):
        if not re.search('paint|skin|body|livery|coach', m['name'], re.I) or re.search('^int|glass|rim|wheel|brake|caliper|carbon', m['name'], re.I):
            continue
        uv, area = [], []
        for mat, p, t, ix in k.meshes:
            if mat == i:
                q = p[ix]
                area.append(np.linalg.norm(np.cross(q[:, 1] - q[:, 0], q[:, 2] - q[:, 0]), axis=1))
                uv.append(t[ix].mean(1))
        if uv:
            rank = ('damage' in m['shader'].lower(), sum(a.sum() for a in area))
            if best is None or rank > best[0]:
                best = rank, m, np.concatenate(uv), np.concatenate(area)
    return best and best[1:]


def dominant(c, w):
    key = (np.clip(srgb(c), 0, 1) * 15 + .5).astype(int) @ [256, 16, 1]
    _, inv = np.unique(key, return_inverse=True)
    m = inv == np.bincount(inv, w).argmax()
    return (c[m] * w[m, None]).sum(0) / w[m].sum()


def preview(path, colour):
    a = np.asarray(Image.open(path).convert('RGB').resize((640, 360))) / 255
    a = a[90:324, 77:563].reshape(-1, 3)
    h, s, v = hsv(a)
    m = (np.abs((h - hsv(srgb(colour))[0] + 180) % 360 - 180) < 28) & (s > .35) & (v > .15)
    if m.sum() < .02 * len(a):
        return None
    q = a[m]
    lo, hi = np.percentile(q.max(1), [55, 90])
    return np.median(q[(q.max(1) >= lo) & (q.max(1) <= hi)], 0)


rows = []
for car in sorted(os.listdir(CARS)):
    d = os.path.join(CARS, car)
    skins = os.path.join(d, 'skins')
    kn5 = [f for f in os.listdir(d) if f.lower().endswith('.kn5') and not re.search(r'collider|lod_?[b-e]|_low|driver', f, re.I)] if os.path.isdir(skins) else []
    if not kn5 or not FILTER.search(car):
        continue
    try:
        k = Kn5(os.path.join(d, max(kn5, key=lambda f: os.path.getsize(os.path.join(d, f)))))
        m, uv, area = paint(k)
    except Exception as e:
        print(f'{car}: {e!r}', file=sys.stderr)
        continue
    for skin in os.listdir(skins):
        s = os.path.join(skins, skin)
        if not os.path.exists(os.path.join(s, 'preview.jpg')):
            continue
        own = {f.lower(): os.path.join(s, f) for f in os.listdir(s)}
        read = lambda n: open(own[n.lower()], 'rb').read() if n.lower() in own else k.tex[n.lower()]
        try:
            a = pixels(read(m['t']['txDiffuse']), 512)
            t = a[(uv[:, 1] % 1 * a.shape[0]).astype(int) % a.shape[0], (uv[:, 0] % 1 * a.shape[1]).astype(int) % a.shape[1]]
            c = lin(t[:, :3])
            if 'txDetail' in m['t'] and m['p'].get('useDetail', 1) > .5:
                det = lin(pixels(read(m['t']['txDetail']), 128)[..., :3]).reshape(-1, 3).mean(0)
                c = c * (det + (1 - det) * t[:, 3:])
            c = dominant(c, area)
            h, sat, v = hsv(srgb(c))
            q = preview(os.path.join(s, 'preview.jpg'), c) if sat > .45 and v > .12 else None
        except Exception:
            continue
        if q is not None:
            # ksAmbient x ambient + ksDiffuse x sun x sin 35 deg, x exposure (track/look.rs)
            e = (m['p'].get('ksAmbient', 0) * 4.016 + m['p'].get('ksDiffuse', 0) * 13.2767 * .5736) * .28
            x = 1.1 * e * srgb(c)
            off = lambda y: (hsv(q)[0] - hsv(y)[0] + 180) % 360 - 180
            rows.append((float(h), float(off(srgb(c))), float(off(x / (1 + x ** 4) ** .25))))
rows = np.array(rows)
print(f'{len(rows)} liveries: preview hue minus the raw colour / minus `shown`, median (median distance)')
for lo in range(0, 360, 20):
    r = rows[(rows[:, 0] >= lo) & (rows[:, 0] < lo + 20)]
    if len(r):
        print(f'{lo:3d}..{lo + 20:3d} {len(r):4d}  {np.median(r[:, 1]):+6.1f} ({np.median(abs(r[:, 1])):4.1f})   {np.median(r[:, 2]):+6.1f} ({np.median(abs(r[:, 2])):4.1f})')
