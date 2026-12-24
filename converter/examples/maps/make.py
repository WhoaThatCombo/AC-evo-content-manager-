"""Makes the example projects beside this file (numpy only).

  python make.py            writes small_circuit, touge and change_a_track

The projects are what the track editor would save; the ground files are
heights (f32) and paint (u8), row by row in +z.
"""
import json, math, os
import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))


def noise(x, z, seed):
    r = np.random.RandomState(seed)
    n = 64
    t = r.rand(n, n) * 2 - 1
    xi, zi = np.floor(x).astype(int), np.floor(z).astype(int)
    fx, fz = x - xi, z - zi
    fx, fz = fx * fx * (3 - 2 * fx), fz * fz * (3 - 2 * fz)
    a, b = t[zi % n, xi % n], t[zi % n, (xi + 1) % n]
    c, d = t[(zi + 1) % n, xi % n], t[(zi + 1) % n, (xi + 1) % n]
    return (a * (1 - fx) + b * fx) * (1 - fz) + (c * (1 - fx) + d * fx) * fz


def fbm(x, z, octaves, seed):
    s, a, t = 0, 1.0, 0
    for o in range(octaves):
        s = s + a * noise(x * 2 ** o, z * 2 ** o, seed + o)
        t += a
        a *= 0.5
    return s / t


class Ground:
    def __init__(self, nx, nz, cell, f):
        self.nx, self.nz, self.cell = nx, nz, cell
        self.x0, self.z0 = -(nx - 1) * cell / 2, -(nz - 1) * cell / 2
        x = self.x0 + np.arange(nx) * cell
        z = self.z0 + np.arange(nz) * cell
        self.X, self.Z = np.meshgrid(x, z)
        self.h = f(self.X, self.Z).astype(np.float32)
        self.paint = np.zeros((nz, nx), np.uint8)

    def at(self, x, z):
        i = min(max((x - self.x0) / self.cell, 0), self.nx - 1.001)
        j = min(max((z - self.z0) / self.cell, 0), self.nz - 1.001)
        a, b = int(i), int(j)
        u, v = i - a, j - b
        h = self.h
        return float((h[b, a] * (1 - u) + h[b, a + 1] * u) * (1 - v) + (h[b + 1, a] * (1 - u) + h[b + 1, a + 1] * u) * v)

    def save(self, d):
        self.h.tofile(os.path.join(d, "terrain.f32"))
        self.paint.tofile(os.path.join(d, "terrain.u8"))
        return {"nx": self.nx, "nz": self.nz, "cell": self.cell, "x0": self.x0, "z0": self.z0, "heights": "terrain.f32", "paint": "terrain.u8"}


def smooth_heights(pts, y, closed, passes):
    y = list(y)
    n = len(y)
    for _ in range(passes):
        o = y[:]
        for i in range(n):
            if closed or 0 < i < n - 1:
                y[i] = 0.25 * o[i - 1] + 0.5 * o[i] + 0.25 * o[(i + 1) % n]
    return y


def write(name, p):
    d = os.path.join(HERE, name)
    os.makedirs(d, exist_ok=True)
    g = p.pop("_ground", None)
    if g is not None:
        p["terrain"] = g.save(d)
    with open(os.path.join(d, "map.json"), "w", newline="\n") as f:
        json.dump(p, f, indent=1)
        f.write("\n")


def r1(v):
    return [round(float(x), 2) for x in v]


# ---------------------------------------------------------------- circuit --

def circuit():
    g = Ground(177, 145, 8.0, lambda x, z: 9 * fbm(x / 330 + 3, z / 330 + 7, 4, 11) + 5 * np.tanh((z - 60) / 260) + 0.00008 * (x ** 2 + z ** 2) * 0.35)
    pts = [(-330, -300), (-150, -304), (40, -304), (215, -290), (330, -235), (372, -130), (318, -40), (205, -10), (120, 40), (150, 130), (255, 172), (300, 262),
           (225, 338), (105, 322), (30, 232), (-55, 160), (-150, 190), (-232, 270), (-352, 262), (-405, 160), (-360, 60), (-300, -30), (-352, -120), (-432, -190), (-425, -268)]
    y = smooth_heights(pts, [g.at(*q) for q in pts], True, 6)
    # the start straight is nearly level
    for i in (0, 1, 2):
        y[i] = (y[0] + y[1] + y[2]) / 3
    nodes = []
    for i, ((x, z), h) in enumerate(zip(pts, y)):
        n = {"pos": r1((x, h, z)), "width": 13.0 if i in (0, 1, 2, 24) else 11.0, "bank": 0.0, "left": None, "right": None, "tight": False}
        nodes.append(n)
    # run-off and gravel where cars leave the road
    nodes[3]["right"] = "gravel"
    nodes[5]["right"] = "grass"
    nodes[6]["bank"] = 3.0
    nodes[10]["right"] = "gravel"
    nodes[13]["right"] = "grass"
    nodes[17]["right"] = "asphalt"
    nodes[20]["right"] = "grass"
    nodes[8]["left"] = "gravel"
    nodes[9]["left"] = "grass"
    objs = []

    def put(kind, x, z, yaw=0.0, **k):
        objs.append({"id": "o%d" % (len(objs) + 1), "kind": kind, "pos": r1((x, g.at(x, z), z)), "yaw": yaw, **k})

    def prop(a, x, z, yaw=0.0, **k):
        put("prop", x, z, yaw, asset=a, **k)

    def row(a, l, **k):
        put("line_of_props", 0, 0, asset=a, points=[r1((x, g.at(x, z), z)) for x, z in l], **k)

    # the straight runs along +x at z = -302: its left is -z
    prop("grandstand", -120, -334, 0.0)
    prop("grandstand", -92, -334, 0.0)
    prop("grandstand", -64, -334, 0.0)
    prop("start_gantry", 30, -304, -90.0)
    for a, x in (("board_200", 30), ("board_150", 80), ("board_100", 130), ("board_50", 180)):
        prop(a, x + 20, -313.5, -90.0)
    prop("footbridge", 292, -262, -66.0)
    prop("marshal_post", 226, -322, 0.0)
    prop("marshal_post", 396, -120, -90.0)
    prop("marshal_post", 178, 172, -130.0)
    prop("marshal_post", -430, 170, 90.0)
    prop("marshal_post", -268, -60, -60.0)
    row("tyre_wall", [(300, -322), (352, -296), (396, -240)][::-1])
    row("tyre_wall", [(318, 196), (344, 250), (330, 300)][::-1])
    row("armco", [(-280, -318), (-160, -318)][::-1])
    row("catch_fence", [(-150, -318), (-30, -318)][::-1])
    row("armco", [(-30, -318), (200, -318)][::-1])
    row("armco", [(412, -200), (418, -110), (376, -14), (300, 30)][::-1])
    row("fence", [(-470, -330), (-470, 330), (380, 420), (470, 200), (470, -330)])
    row("banner", [(-6, -317), (50, -317)][::-1])
    prop("billboard_1", 352, -330, -40.0)
    prop("billboard_3", 118, 90, 200.0)
    prop("billboard_7", -200, 330, 180.0)
    for x in (-250, -170, -90, -10, 70):
        prop("floodlight", x, -345, 0.0)
    prop("house_a", 20, 60, 30.0)
    prop("barn", -40, 40, 100.0)
    prop("tower_block", -330, 390, 180.0)
    prop("warehouse", -120, -250, 90.0)
    prop("container", -98, -262, 90.0)
    prop("tent", -60, -252, 0.0)
    prop("tent", -50, -252, 0.0)
    prop("hay_bale", 10, 40, 10.0)
    put("parked_car", -78, -256, 20.0, model="golf")
    put("parked_car", -74, -256, 20.0, model="bmw_e30")
    woods = [([(-140, 20), (90, 60), (60, 170), (-40, 110), (-150, 140)], 0.8, ["tree_oak", "tree_beech", "tree_small", "bush_big"], 3),
             ([(-560, 300), (-300, 330), (100, 400), (420, 360), (560, 540), (-560, 560)], 0.55, ["tree_oak", "tree_beech", "tree_spruce", "bush"], 5),
             ([(440, -560), (680, -560), (680, 560), (470, 500), (450, 100)], 0.55, ["tree_spruce", "tree_pine", "tree_beech", "bush"], 7),
             ([(-690, -560), (-500, -560), (-490, 300), (-690, 300)], 0.5, ["tree_spruce", "tree_beech", "tree_oak", "bush"], 9),
             ([(-480, -560), (420, -560), (420, -400), (-480, -400)], 0.45, ["tree_beech", "tree_oak", "tree_small", "bush_big"], 13),
             ([(200, -230), (320, -170), (300, -90), (180, -70)], 0.5, ["tree_small", "bush", "bush_big", "tree_beech"], 17)]
    for poly, n, a, s in woods:
        put("scatter", 0, 0, assets=a, points=[r1((x, g.at(x, z), z)) for x, z in poly], per_100m2=n, seed=s)
        # leaves on the ground under the trees
        q = np.array(poly)
        ins = np.zeros(g.paint.shape, bool)
        j = len(poly) - 1
        for i in range(len(poly)):
            (xi, zi), (xj, zj) = q[i], q[j]
            c = ((zi > g.Z) != (zj > g.Z)) & (g.X < (xj - xi) * (g.Z - zi) / (zj - zi + 1e-9) + xi)
            ins ^= c
            j = i
        g.paint[ins] = 8
    dry = fbm(g.X / 140, g.Z / 140, 3, 77) > 0.22
    g.paint[dry & (g.paint == 0)] = 1
    lot = (abs(g.X + 80) < 60) & (abs(g.Z + 252) < 18)
    g.paint[lot] = 6
    # people on the stands' foot, a marshal, a few in the paddock
    put("crowd", 0, 0, points=[r1((x, g.at(x, z), z)) for x, z in ((-140, -327), (-20, -327), (-20, -320), (-140, -320))], per_100m2=16, seed=4, pose="stand")
    put("crowd", 0, 0, points=[r1((x, g.at(x, z), z)) for x, z in ((-66, -248), (-44, -248), (-44, -242), (-66, -242))], per_100m2=8, seed=5, pose="stand")
    put("person", 228, -319, 0.0, pose="marshal")
    put("flyover_camera", 0, 0, keys=[{"pos": r1((-210, g.at(-210, -330) + 9, -330)), "look": r1((-60, y[1] + 2, -304)), "fov": 40, "t": 0},
                                      {"pos": r1((-190, g.at(-190, -330) + 11, -330)), "look": r1((-60, y[1] + 2, -304)), "fov": 40, "t": 14}])
    put("freeroam_place", -80, -252, name="Paddock", type="parking", spots=[r1((x, g.at(x, -246), -246)) + [180.0] for x in (-110, -104, -98, -92)])
    write("small_circuit", {
        "format": "acecm-map", "version": 1, "id": "hollow_park", "name": "Hollow Park", "author": "ACECM", "description": "A small club circuit in rolling meadows.",
        "base": {"kind": "new"}, "place": {"country": "GB", "lat": 52.4, "lon": -1.3}, "layout": {"id": "full", "closed": True, "racing_line": "r1"},
        "roads": [{"id": "r1", "name": "Circuit", "preset": "race", "closed": True, "nodes": nodes, "surface": "asphalt", "markings": "race", "edge_left": "grass", "edge_right": "grass",
                   "lanes": {"forward": 1, "back": 0, "speed_kmh": 200}, "traffic": False, "shape_terrain": 16.0}],
        "junctions": [], "objects": objs, "removed": [], "traffic": {"side": "left", "density": 0.0}, "crowd": {"density": 1.0}, "_ground": g})


# ------------------------------------------------------------------ touge --

def touge():
    def shape(x, z):
        ridge = 150 * np.exp(-((x + 40 + 60 * np.sin(z / 260)) / 330) ** 2) * (0.35 + 0.65 / (1 + np.exp(-(z + 150) / 170)))
        return ridge + 26 * fbm(x / 260 + 5, z / 260 + 9, 5, 21) + 6 * fbm(x / 60, z / 60, 3, 31)
    g = Ground(193, 209, 8.0, shape)
    # up the flank in hairpins
    pts = [(560, -640), (500, -560), (470, -460), (505, -360), (450, -285), (350, -300), (268, -262), (300, -182), (395, -150), (440, -80), (380, -22), (270, -48), (178, -20),
           (205, 62), (300, 92), (352, 160), (290, 222), (185, 200), (95, 226), (110, 312), (200, 352), (235, 432), (165, 498), (60, 470), (-40, 500), (-130, 590)]
    want = [g.at(*q) for q in pts]
    # a steady climb, near the ground
    d = [0]
    for a, b in zip(pts, pts[1:]):
        d.append(d[-1] + math.dist(a, b))
    lin = np.interp(d, [0, d[-1]], [want[0] + 1, max(want[-1], want[0] + 120)])
    y = smooth_heights(pts, [0.35 * w + 0.65 * l for w, l in zip(want, lin)], False, 3)
    nodes = [{"pos": r1((x, h, z)), "width": 7.0, "bank": 0.0, "left": None, "right": None, "tight": False} for (x, z), h in zip(pts, y)]
    for i, b in ((6, -4.0), (10, 4.0), (12, -4.0), (16, 4.0), (18, -4.0), (22, 4.0)):
        nodes[i]["bank"] = -b
        nodes[i]["width"] = 8.5
    for i in range(3, 24, 2):
        nodes[i]["right"] = "barrier"
        nodes[i + 1]["right"] = "gravel"
    objs = []
    tris = g

    def put(kind, x, z, yaw=0.0, y0=None, **k):
        objs.append({"id": "o%d" % (len(objs) + 1), "kind": kind, "pos": r1((x, tris.at(x, z) if y0 is None else y0, z)), "yaw": yaw, **k})

    vill = [(500, -560), (430, -590), (350, -600), (270, -570), (200, -580)]
    vy = [y[1]] + [g.at(*q) for q in vill[1:]]
    vy = smooth_heights(vill, vy, False, 2)
    roads = [
        {"id": "pass", "name": "Pass road", "preset": "two_lane", "closed": False, "nodes": nodes, "surface": "old_asphalt", "markings": "two_lane", "edge_left": "gravel", "edge_right": "gravel",
         "lanes": {"forward": 1, "back": 1, "speed_kmh": 60}, "traffic": True, "shape_terrain": 10.0},
        {"id": "village", "name": "Village street", "preset": "two_lane", "closed": False, "nodes": [{"pos": r1((x, h, z)), "width": 6.0, "bank": 0, "left": None, "right": None, "tight": False} for (x, z), h in zip(vill, vy)],
         "surface": "asphalt", "markings": "two_lane", "edge_left": "concrete", "edge_right": "concrete", "lanes": {"forward": 1, "back": 1, "speed_kmh": 50}, "traffic": True, "shape_terrain": 14.0},
    ]
    for x, z, yaw, a in ((455, -556, 170, "house_a"), (400, -566, 190, "house_b"), (345, -572, 180, "house_c"), (380, -622, 0, "house_a"), (300, -612, 10, "house_b"), (240, -546, 180, "shop"), (430, -618, 10, "house_c")):
        put("prop", x, z, yaw, asset=a)
    put("prop", 205, -540, 180, asset="petrol_station")
    put("line_of_props", 0, 0, asset="lamp", spacing=32, points=[r1((x, g.at(x, z), z)) for x, z in ((470, -583), (430, -597), (350, -607), (270, -577), (205, -586))])
    put("freeroam_place", 330, -560, name="Village", type="parking", spots=[r1((x, g.at(x, -556), -556)) + [180.0] for x in (318, 323, 328)])
    put("freeroam_place", 205, -540, name="Petrol station", type="gas", spots=[r1((201, g.at(201, -543), -543)) + [90.0]])
    put("freeroam_place", -130, 590, name="Summit", type="landmark", spots=[r1((pts[-2][0], y[-2], pts[-2][1])) + [-45.0]])
    put("prop", -20, 520, 150, asset="billboard_8")
    put("prop", 520, -400, 200, asset="sign_bend_left")
    for poly, n, a, s in (([(-700, -760), (150, -700), (180, -300), (120, 100), (60, 440), (-200, 480), (-700, 760)], 0.5, ["tree_spruce", "tree_pine", "tree_spruce", "bush_big", "rock_big"], 3),
                          ([(210, -480), (440, -500), (430, -320), (330, -320), (240, -300)], 0.6, ["tree_beech", "tree_small", "bush", "tree_oak"], 4),
                          ([(330, -260), (420, -230), (420, -180), (320, -205)], 0.8, ["tree_spruce", "bush_big", "rock_small"], 5),
                          ([(480, -300), (760, -300), (760, 760), (300, 760), (270, 500), (400, 200), (500, 0)], 0.5, ["tree_spruce", "tree_pine", "tree_beech", "bush"], 6),
                          ([(180, 90), (300, 130), (280, 190), (180, 170), (120, 190), (110, 60)], 0.8, ["tree_spruce", "tree_pine", "bush_big", "boulder"], 8)):
        put("scatter", 0, 0, assets=a, points=[r1((x, g.at(x, z), z)) for x, z in poly], per_100m2=n, seed=s)
    g.paint[fbm(g.X / 90, g.Z / 90, 4, 78) > 0.05] = 8
    write("touge", {
        "format": "acecm-map", "version": 1, "id": "spruce_pass", "name": "Spruce Pass", "author": "ACECM", "description": "A mountain road with a village at its foot.",
        "base": {"kind": "new"}, "place": {"country": "JP", "lat": 36.5, "lon": 138.7}, "layout": {"id": "uphill", "closed": False, "racing_line": "pass"},
        "roads": roads, "junctions": [{"id": "j1", "pos": nodes[1]["pos"], "ends": [["village", "start"]], "kind": "give_way"}], "objects": objs, "removed": [],
        "traffic": {"side": "left", "density": 1.0}, "crowd": {"density": 1.0}, "_ground": g})


# ----------------------------------------------------------------- change --

def change():
    """Changes the small circuit (built first): other pit and grid places, a
    sector line, a TV camera, a shot, lamps, a house, and no footbridge."""
    write("change_a_track", {
        "format": "acecm-map", "version": 1, "id": "hollow_night", "name": "Hollow Park Night", "author": "ACECM", "description": "Hollow Park with lamps.",
        "base": {"kind": "track", "folder": "hollow_park"}, "layout": {"id": "full", "closed": True},
        "roads": [], "junctions": [],
        "objects": [
            {"id": "grid0", "kind": "grid_spot", "pos": [-60.0, 1.0, -306.0], "yaw": 90.0, "order": 0},
            {"id": "g_new", "kind": "grid_spot", "pos": [-260.0, 1.0, -302.0], "yaw": 90.0, "order": 24},
            {"id": "p_new", "kind": "pit_spot", "pos": [-90.0, 1.0, -246.0], "yaw": 180.0, "order": 40},
            {"id": "s1", "kind": "sector_line", "pos": [0, 0, 0], "left": [379.0, 1.0, -130.0], "right": [365.0, 1.0, -130.0], "order": 1},
            {"id": "tv1", "kind": "tv_camera", "pos": [250.0, 9.0, -320.0], "yaw": 0.0, "target": "car", "fov_near": 40.0, "fov_far": 6.0, "from": 100.0, "to": 700.0, "set": 2},
            {"id": "shot", "kind": "flyover_camera", "pos": [0, 0, 0], "keys": [{"pos": [60.0, 12.0, -340.0], "look": [0.0, 2.0, -302.0], "fov": 35, "t": 0}, {"pos": [72.0, 12.0, -340.0], "look": [0.0, 2.0, -302.0], "fov": 35, "t": 15}]},
            {"id": "l1", "kind": "light", "pos": [0.0, 14.0, -322.0], "yaw": 180.0, "pitch": 60.0, "color": [255, 214, 160], "lumens": 20000, "radius": 45.0, "cone": 110.0, "night_only": True},
            {"id": "h1", "kind": "prop", "pos": [-20.0, 1.0, -262.0], "yaw": 180.0, "asset": "house_b"},
            {"id": "row", "kind": "line_of_props", "pos": [0, 0, 0], "asset": "lamp", "points": [[-200.0, 1.0, -319.0], [180.0, 1.0, -319.0]], "spacing": 40.0},
            {"id": "car1", "kind": "parked_car", "pos": [-30.0, 1.0, -250.0], "yaw": 45.0, "model": "van"},
            {"id": "roam", "kind": "freeroam_place", "pos": [-80.0, 1.0, -246.0], "yaw": 0.0, "name": "Paddock", "type": "parking", "spots": [[-120.0, 1.0, -246.0, 180.0]]},
        ],
        "removed": ["lib_footbridge_0_-1"], "traffic": {"side": "left", "density": 0.0}, "crowd": {"density": 1.0}})


if __name__ == "__main__":
    circuit()
    touge()
    change()
