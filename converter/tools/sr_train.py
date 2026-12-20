"""Train the converter's texture upscaler (aceconv car::sr): one small
network per map kind (graphic, photo, normal, mask) and scale (2, 4).

  py tools/sr_train.py --kind graphic --scale 2      (one network; SR_ROOT = the work folder)
  py tools/sr_train.py --export --out src/car       (all checkpoints -> sr_weights.bin + sr_ref.bin)

Data: the converter's example srdata writes data/train/<kind>_x<s>_{hr,lr}.u8
(192 px HR crops, raw u8 H x W x C) and data/eval/<kind>/*.png:
  cargo run --release --example srdata -- <SR_ROOT>/data <AC1 cars dir> <list>
Shipped: F 56, 4 hidden convs, 50k iterations of batch 32, L1, Adam with a
one-cycle schedule (max 1e-3), gradient norm clipped at 0.5; then --export
--out src/car writes sr_weights.bin and sr_ref.bin (the Rust tests' reference).

The network works at the LR size:
conv3x3 in->F, PReLU, (conv3x3 F->F, PReLU) x N, conv3x3 F->C*s*s, pixel
shuffle, plus the bilinear (half-pixel) upscale of the input. Replicate
padding throughout (the Rust engine clamps the same way).
"""
import argparse, math, os, struct, sys, time
import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

# data/, ckpt/ and the exports live here (SR_ROOT, else beside this script)
ROOT = os.environ.get("SR_ROOT") or os.path.dirname(os.path.abspath(__file__))
P = 192
KINDS = {"graphic": 0, "photo": 1, "normal": 2, "mask": 3}
CH = {"graphic": 3, "photo": 3, "normal": 3, "mask": 1}


class Net(nn.Module):
    def __init__(self, c, feat, convs, scale):
        super().__init__()
        self.c, self.feat, self.convs, self.scale = c, feat, convs, scale
        L = [nn.Conv2d(c, feat, 3, padding=1, padding_mode="replicate"), nn.PReLU(feat)]
        for _ in range(convs):
            L += [nn.Conv2d(feat, feat, 3, padding=1, padding_mode="replicate"), nn.PReLU(feat)]
        L += [nn.Conv2d(feat, c * scale * scale, 3, padding=1, padding_mode="replicate")]
        self.body = nn.Sequential(*L)
        last = L[-1]
        nn.init.zeros_(last.bias)
        with torch.no_grad():
            last.weight.mul_(0.1)

    def forward(self, x):
        y = F.pixel_shuffle(self.body(x), self.scale)
        return y + F.interpolate(x, scale_factor=self.scale, mode="bilinear", align_corners=False)


class Source:
    """One kind's crops, memory-mapped: hr (n, P, P, c), lr (n, P/s, P/s, c)."""

    def __init__(self, kind, scale):
        c = CH[kind]
        d = os.path.join(ROOT, "data", "train")
        hr = np.memmap(os.path.join(d, f"{kind}_x{scale}_hr.u8"), dtype=np.uint8, mode="r")
        lr = np.memmap(os.path.join(d, f"{kind}_x{scale}_lr.u8"), dtype=np.uint8, mode="r")
        n = hr.size // (P * P * c)
        q = P // scale
        self.hr = hr[: n * P * P * c].reshape(n, P, P, c)
        self.lr = lr[: n * q * q * c].reshape(n, q, q, c)
        self.n, self.c = n, c


class Data:
    def __init__(self, kind, scale):
        self.kind, self.scale = kind, scale
        self.srcs = [(Source(kind, scale), 1.0)]
        if kind == "mask":
            # few real masks at 1024 px or more: single channels of the
            # colour maps stand in for most of the batch (masks are greyscale
            # shading, gradients and edges too)
            self.srcs = [(self.srcs[0][0], 0.35), (Source("photo", scale), 0.4), (Source("graphic", scale), 0.25)]
        for src, f in self.srcs:
            print(f"{kind} x{scale}: {src.n} crops (c={src.c}, share {f})", flush=True)

    def pick(self, bs, g):
        """(source, crop index, channel or None) per batch item."""
        out = []
        cum = np.cumsum([f for _, f in self.srcs])
        for _ in range(bs):
            u = torch.rand(1, generator=g).item() * cum[-1]
            src = self.srcs[int(np.searchsorted(cum, u, side="right"))][0]
            i = torch.randint(0, src.n, (1,), generator=g).item()
            ch = torch.randint(0, src.c, (1,), generator=g).item() if (self.kind == "mask" and src.c == 3) else None
            out.append((src, i, ch))
        return out

    def batch(self, bs, lp, dev, g):
        s = self.scale
        q = P // s
        ls, hs = [], []
        for src, i, ch in self.pick(bs, g):
            x = torch.randint(0, q - lp + 1, (1,), generator=g).item()
            y = torch.randint(0, q - lp + 1, (1,), generator=g).item()
            l = np.asarray(src.lr[i, y:y + lp, x:x + lp])
            h = np.asarray(src.hr[i, y * s:(y + lp) * s, x * s:(x + lp) * s])
            if ch is not None:
                l, h = l[..., ch:ch + 1], h[..., ch:ch + 1]
            ls.append(l)
            hs.append(h)
        lr = torch.from_numpy(np.stack(ls)).to(dev).permute(0, 3, 1, 2).float() / 255.0
        hr = torch.from_numpy(np.stack(hs)).to(dev).permute(0, 3, 1, 2).float() / 255.0
        # augment: flips / transpose (normal maps: the vector turns with the
        # texture), colour order for colour maps, inversion for masks
        a = torch.randint(0, 8, (1,), generator=g).item()
        if a & 1:
            lr, hr = lr.flip(3), hr.flip(3)
            if self.kind == "normal":
                lr[:, 0], hr[:, 0] = 1 - lr[:, 0], 1 - hr[:, 0]
        if a & 2:
            lr, hr = lr.flip(2), hr.flip(2)
            if self.kind == "normal":
                lr[:, 1], hr[:, 1] = 1 - lr[:, 1], 1 - hr[:, 1]
        if a & 4:
            lr, hr = lr.transpose(2, 3), hr.transpose(2, 3)
            if self.kind == "normal":
                lr, hr = lr[:, [1, 0, 2]], hr[:, [1, 0, 2]]
        if self.kind in ("graphic", "photo"):
            perm = torch.randperm(3, generator=g).tolist()
            lr, hr = lr[:, perm], hr[:, perm]
        if self.kind == "mask" and torch.rand(1, generator=g).item() < 0.5:
            lr, hr = 1 - lr, 1 - hr
        return lr.contiguous(), hr.contiguous()


TAG = ""


def ckpt_path(kind, scale):
    return os.path.join(ROOT, "ckpt" + TAG, f"{kind}_x{scale}.pt")


def quick_eval(kind, scale, net, dev="cuda"):
    """Mean PSNR (and normal angle error) of `net` on the eval windows."""
    import glob
    from PIL import Image
    ps, an = [], []
    for hp in sorted(glob.glob(os.path.join(ROOT, "data", "eval", kind, "*_hr.png"))):
        hr = np.asarray(Image.open(hp)).astype(np.float64)
        lr = np.asarray(Image.open(hp.replace("_hr.png", f"_x{scale}_lr.png")))
        x = torch.from_numpy(lr.reshape(lr.shape[0], lr.shape[1], -1).copy()).permute(2, 0, 1)[None].float().to(dev) / 255
        with torch.no_grad():
            y = net(x)[0].clamp(0, 1).permute(1, 2, 0).cpu().numpy()
        o = 16 * scale
        y = np.round(y[o:o + 384, o:o + 384] * 255).reshape(hr.shape)
        if kind == "normal":
            a, b = y / 127.5 - 1, hr / 127.5 - 1
            a /= np.linalg.norm(a, axis=-1, keepdims=True) + 1e-8
            b /= np.linalg.norm(b, axis=-1, keepdims=True) + 1e-8
            an.append(np.degrees(np.arccos(np.clip((a * b).sum(-1), -1, 1))).mean())
        ps.append(10 * np.log10(255 ** 2 / max(((y - hr) ** 2).mean(), 1e-9)))
    return float(np.mean(ps)), (float(np.mean(an)) if an else None)


def train(a):
    torch.set_num_threads(2)
    dev = "cuda"
    data = Data(a.kind, a.scale)
    net = Net(CH[a.kind], a.feat, a.convs, a.scale).to(dev)
    print("params", sum(p.numel() for p in net.parameters()), flush=True)
    opt = torch.optim.Adam(net.parameters(), lr=a.lr)
    sched = torch.optim.lr_scheduler.OneCycleLR(opt, max_lr=a.lr, total_steps=a.iters, pct_start=0.05, final_div_factor=100)
    g = torch.Generator().manual_seed(1234)
    lp = 48 if a.scale == 2 else 40
    t0, run = time.time(), 0.0
    for it in range(1, a.iters + 1):
        lr, hr = data.batch(a.batch, lp, dev, g)
        out = net(lr)
        loss = F.l1_loss(out, hr)
        opt.zero_grad(set_to_none=True)
        loss.backward()
        torch.nn.utils.clip_grad_norm_(net.parameters(), 0.5)
        opt.step()
        sched.step()
        run = 0.98 * run + 0.02 * loss.item() if it > 1 else loss.item()
        if it % 2000 == 0 or it == a.iters:
            print(f"{it} l1 {run:.5f} {time.time() - t0:.0f}s", flush=True)
        if a.sleep:
            time.sleep(a.sleep)
    os.makedirs(os.path.dirname(ckpt_path(a.kind, a.scale)), exist_ok=True)
    torch.save({"feat": a.feat, "convs": a.convs, "state": net.state_dict()}, ckpt_path(a.kind, a.scale))
    net.eval()
    print("eval", a.kind, a.scale, quick_eval(a.kind, a.scale, net), flush=True)


def load(kind, scale, half=True):
    ck = torch.load(ckpt_path(kind, scale), map_location="cpu")
    net = Net(CH[kind], ck["feat"], ck["convs"], scale)
    net.load_state_dict(ck["state"])
    if half:
        # the shipped weights are f16: round them the same way here
        with torch.no_grad():
            for p in net.parameters():
                p.copy_(p.half().float())
    return net.eval()


def ref_input(c, w=13, h=11):
    """A fixed test image (u8, C x H x W): edges, gradients and noise."""
    y, x = np.mgrid[0:h, 0:w]
    out = []
    for k in range(c):
        v = ((x * (37 + 11 * k) + y * (91 - 7 * k) + 53 * k) % 256).astype(np.float64)
        v = np.where((x + y + k) % 5 < 2, 255 - v, v)
        v = np.where(x > w // 2, v * 0.3 + 120, v)
        out.append(v)
    return np.clip(np.stack(out), 0, 255).astype(np.uint8)


def export(a):
    """sr_weights.bin: "ACSR" u32 version, u32 count, then per net: u8 kind,
    u8 scale, u8 channels, u8 feat, u8 convs, u8[3] 0, then for each conv its
    weights as f16 [ky][kx][cin][cout] and bias f16 [cout], after each
    hidden conv its PReLU slopes f16 [cout].
    sr_ref.bin: per net, the f32 output (C x H*s x W*s) of `ref_input`."""
    nets = []
    for kind in KINDS:
        for s in (2, 4):
            if os.path.exists(ckpt_path(kind, s)):
                nets.append((kind, s, load(kind, s)))
    wb = bytearray(b"ACSR" + struct.pack("<II", 1, len(nets)))
    rb = bytearray(b"ACSRREF1" + struct.pack("<I", len(nets)))
    for kind, s, net in nets:
        wb += struct.pack("<BBBBB3x", KINDS[kind], s, net.c, net.feat, net.convs)
        mods = list(net.body)
        for i, m in enumerate(mods):
            if isinstance(m, nn.Conv2d):
                w = m.weight.detach().permute(2, 3, 1, 0).contiguous()  # ky kx cin cout
                wb += w.half().numpy().tobytes()
                wb += m.bias.detach().half().numpy().tobytes()
            elif isinstance(m, nn.PReLU):
                wb += m.weight.detach().half().numpy().tobytes()
        x = torch.from_numpy(ref_input(net.c)).float()[None] / 255.0
        with torch.no_grad():
            y = net(x)[0].double().numpy().astype(np.float32)
        rb += struct.pack("<BB2x", KINDS[kind], s) + y.tobytes()
        print(kind, s, "params", sum(p.numel() for p in net.parameters()))
    out = a.out or ROOT
    open(os.path.join(out, "sr_weights.bin"), "wb").write(bytes(wb))
    open(os.path.join(out, "sr_ref.bin"), "wb").write(bytes(rb))
    print("weights", len(wb), "bytes; ref", len(rb), "bytes ->", out)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--kind", default="graphic")
    ap.add_argument("--scale", type=int, default=2)
    ap.add_argument("--iters", type=int, default=50000)
    ap.add_argument("--batch", type=int, default=32)
    ap.add_argument("--feat", type=int, default=56)
    ap.add_argument("--convs", type=int, default=4)
    ap.add_argument("--lr", type=float, default=1e-3)
    ap.add_argument("--sleep", type=float, default=0.0)
    ap.add_argument("--export", action="store_true")
    ap.add_argument("--out", default="")
    ap.add_argument("--tag", default="")
    a = ap.parse_args()
    TAG = a.tag
    export(a) if a.export else train(a)
