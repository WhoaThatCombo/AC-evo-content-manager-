"""Train the converter's texture upscaler (aceconv car::sr): one small
network per map kind (graphic, photo, normal, mask) and scale (2, 4).

  py tools/sr_train.py --kind graphic --scale 2         (f32 network; SR_ROOT = the work folder)
  py tools/sr_train.py --qat --kind graphic --scale 2   (integer fine-tune of ckpt/ -> ckpt_q/)
  py tools/sr_train.py --export --out src/car          (ckpt_q/ -> sr_weights.bin + sr_ref.bin)

Data: the converter's example srdata writes data/train/<kind>_x<s>_{hr,lr}.u8
(192 px HR crops, raw u8 H x W x C) and data/eval/<kind>/*.png:
  cargo run --release --example dev -- srdata <SR_ROOT>/data <AC1 cars dir> <list>
f32 stage: F 56, 4 hidden convs, 50k iterations of batch 32, L1, Adam with a
one-cycle schedule (max 1e-3), gradient norm clipped at 0.5.
Integer stage (--qat): per-channel activation steps calibrated on the f32
network (99.99th percentile of |x|, kept: learning them with the L1 loss
clips rare large values and cost up to 0.05 dB PSNR), then
quantisation-aware fine-tuning of the weights from the f32 checkpoint
(--abits 8: int8 activations; 16: int16), 4000 iterations, Adam 2e-6
cosine (the f32 run ended near 4e-7; more moves the network off its
optimum); then --export writes the integer networks and sr_ref.bin (the
Rust tests' reference: this script's exact integer emulation).

The network works at the LR size:
conv3x3 in->F, PReLU, (conv3x3 F->F, PReLU) x N, conv3x3 F->C*s*s, pixel
shuffle, plus the bilinear (half-pixel) upscale of the input. Replicate
padding throughout (the Rust engine clamps the same way).

Integer inference (what sr.rs and the GPU shader compute, exactly):
  input  u8 0..255 (scale 1/255)
  conv   int8 weights per output channel (the input's per-channel activation
         scales folded in), i32 bias, i32 accumulator (bounded at export:
         |bias| + sum |w| * max|input| < 2^31, so no order can overflow)
  hidden PReLU + requantise: y = (acc * M + 2^(sh-1)) >> sh, M = Mp when
         acc >= 0 else Mn (= Mp * slope), |M| <= 2^14, 16 <= sh <= 30,
         clamped to +-Q (127 int8 / 32767 int16)
  last   r = (acc * Mo + 2^(sh-1)) >> sh: the residual in units of 1/2^F of a
         u8 step, pixel-shuffled
  skip   bilinear (half pixel, clamped) in integer: weights are multiples of
         1/(2s), so the skip is exact in units of 1/(4s^2) of a u8 step
  out    u8 = clamp((skip * 2^(G-E) + r * 2^(G-F) + 2^(G-1)) >> G, 0, 255),
         E = log2(4s^2), G = max(E, F)
"""
import argparse, copy, math, os, struct, sys, time
import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

# data/, ckpt/ and the exports live here (SR_ROOT, else beside this script)
ROOT = os.environ.get("SR_ROOT") or os.path.dirname(os.path.abspath(__file__))
P = 192
KINDS = {"graphic": 0, "photo": 1, "normal": 2, "mask": 3}
CH = {"graphic": 3, "photo": 3, "normal": 3, "mask": 1}
QA = {8: 127, 16: 32767}
MMAX = 1 << 14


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


def ste_round(x):
    """round half up, straight-through gradient"""
    return x + (torch.floor(x + 0.5) - x).detach()


def grad_scale(s, g):
    return s * g + (s - s * g).detach()


class QNet(nn.Module):
    """`Net` with the integer engine's quantisers faked in: int8 weights per
    output channel (the input activation scales folded in first), hidden
    activations quantised per channel to +-Q after the PReLU, with LSQ
    (learned step) scales."""

    def __init__(self, net, abits):
        super().__init__()
        self.net, self.abits, self.q = net, abits, QA[abits]
        mods = list(net.body)
        self.nconv = sum(isinstance(m, nn.Conv2d) for m in mods)
        self.a_s = nn.ParameterList([nn.Parameter(torch.ones(net.feat)) for _ in range(self.nconv - 1)])
        self.calibrating = False

    def convs(self):
        return [m for m in self.net.body if isinstance(m, nn.Conv2d)]

    def prelus(self):
        return [m for m in self.net.body if isinstance(m, nn.PReLU)]

    def s_in(self, i, dev):
        if i == 0:
            return torch.full((self.net.c,), 1.0 / 255, device=dev)
        return self.a_s[i - 1].abs() + 1e-12

    def wq(self, i):
        conv = self.convs()[i]
        sin = self.s_in(i, conv.weight.device).view(1, -1, 1, 1)
        wf = conv.weight * sin
        sw = (wf.detach().abs().amax(dim=(1, 2, 3), keepdim=True) / 127).clamp_min(1e-12)
        return ste_round(wf / sw).clamp(-127, 127) * sw / sin

    def forward(self, x):
        convs, prelus = self.convs(), self.prelus()
        a = x
        self.seen = []
        for i, conv in enumerate(convs):
            w = conv.weight if self.calibrating else self.wq(i)
            y = F.conv2d(F.pad(a, (1, 1, 1, 1), mode="replicate"), w, conv.bias)
            if i < len(prelus):
                y = prelus[i](y)
                if self.calibrating:
                    self.seen.append(y.detach())
                    a = y
                    continue
                s = (self.a_s[i].abs() + 1e-12).view(1, -1, 1, 1)
                s = grad_scale(s, 1.0 / math.sqrt(y[:, 0].numel() * self.q))
                a = ste_round((y / s).clamp(-self.q, self.q)) * s
        s = self.net.scale
        return F.pixel_shuffle(y, s) + F.interpolate(x, scale_factor=s, mode="bilinear", align_corners=False)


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


def ckpt_path(kind, scale, q=False):
    return os.path.join(ROOT, "ckpt_q" + TAG if q else "ckpt", f"{kind}_x{scale}.pt")


def eval_windows(kind, scale):
    """(lr u8 HxWxC, hr u8) of the held-out windows."""
    import glob
    from PIL import Image
    out = []
    for hp in sorted(glob.glob(os.path.join(ROOT, "data", "eval", kind, "*_hr.png"))):
        hr = np.asarray(Image.open(hp))
        lr = np.asarray(Image.open(hp.replace("_hr.png", f"_x{scale}_lr.png")))
        out.append((lr.reshape(lr.shape[0], lr.shape[1], -1), hr.reshape(hr.shape[0], hr.shape[1], -1)))
    return out


def scores(kind, scale, outs):
    """Mean PSNR (and normal angle error) of u8 outputs on the windows."""
    ps, an = [], []
    for y, (_, hr) in zip(outs, eval_windows(kind, scale)):
        o = 16 * scale
        y = y[o:o + 384, o:o + 384].astype(np.float64)
        hr = hr.astype(np.float64)
        if kind == "normal":
            a, b = y / 127.5 - 1, hr / 127.5 - 1
            a /= np.linalg.norm(a, axis=-1, keepdims=True) + 1e-8
            b /= np.linalg.norm(b, axis=-1, keepdims=True) + 1e-8
            an.append(np.degrees(np.arccos(np.clip((a * b).sum(-1), -1, 1))).mean())
        ps.append(10 * np.log10(255 ** 2 / max(((y - hr) ** 2).mean(), 1e-9)))
    return float(np.mean(ps)), (float(np.mean(an)) if an else None)


def quick_eval(kind, scale, net, dev="cuda"):
    """`scores` of a float (or fake-quantised) network."""
    outs = []
    for lr, _ in eval_windows(kind, scale):
        x = torch.from_numpy(lr.copy()).permute(2, 0, 1)[None].float().to(dev) / 255
        with torch.no_grad():
            y = net(x)[0].clamp(0, 1).permute(1, 2, 0).cpu().numpy()
        outs.append(np.floor(y * 255 + 0.5).astype(np.uint8))
    return scores(kind, scale, outs)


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


def load(kind, scale):
    ck = torch.load(ckpt_path(kind, scale), map_location="cpu")
    net = Net(CH[kind], ck["feat"], ck["convs"], scale)
    net.load_state_dict(ck["state"])
    return net.eval()


def load_q(kind, scale):
    ck = torch.load(ckpt_path(kind, scale, q=True), map_location="cpu")
    net = Net(CH[kind], ck["feat"], ck["convs"], scale)
    qn = QNet(net, ck["abits"])
    qn.load_state_dict(ck["state"])
    return qn.eval()


def calibrate(qn, data, lp, dev, g, batches=8):
    """Per-channel activation steps from the float network's own ranges."""
    qn.calibrating = True
    seen = None
    with torch.no_grad():
        for _ in range(batches):
            lr, _ = data.batch(32, lp, dev, g)
            qn(lr)
            cur = [y.abs().transpose(0, 1).reshape(y.shape[1], -1) for y in qn.seen]
            seen = cur if seen is None else [torch.cat([s, c[:, ::7]], 1) for s, c in zip(seen, cur)]
            seen = [s[:, ::2] if s.shape[1] > 4_000_000 else s for s in seen]
    qn.calibrating = False
    with torch.no_grad():
        for i, s in enumerate(seen):
            hi = torch.quantile(s[:, :: max(1, s.shape[1] // 1_000_000)].float(), 0.9999 if qn.abits == 8 else 1.0, dim=1)
            qn.a_s[i].copy_((hi / qn.q).clamp_min(1e-6))


def qat(a):
    torch.set_num_threads(2)
    dev = "cuda"
    data = Data(a.kind, a.scale)
    net = load(a.kind, a.scale).to(dev)
    print("f32", quick_eval(a.kind, a.scale, net), flush=True)
    qn = QNet(net, a.abits).to(dev)
    g = torch.Generator().manual_seed(4321)
    lp = 48 if a.scale == 2 else 40
    calibrate(qn, data, lp, dev, g)
    qn.eval()
    print("int calibrated", int_eval(a.kind, a.scale, export_net(qn)), flush=True)
    qn.train()
    scales = list(qn.a_s.parameters())
    groups = [{"params": list(net.parameters())}]
    if a.slr:
        groups.append({"params": scales, "lr": a.lr * a.slr})
    else:
        for p in scales:
            p.requires_grad_(False)
    opt = torch.optim.Adam(groups, lr=a.lr)
    sched = torch.optim.lr_scheduler.CosineAnnealingLR(opt, a.iters, eta_min=a.lr * 0.01)
    t0, run = time.time(), 0.0
    for it in range(1, a.iters + 1):
        lr, hr = data.batch(a.batch, lp, dev, g)
        loss = F.l1_loss(qn(lr), hr)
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
    qn.eval()
    os.makedirs(os.path.dirname(ckpt_path(a.kind, a.scale, q=True)), exist_ok=True)
    torch.save({"feat": net.feat, "convs": net.convs, "abits": a.abits, "state": qn.state_dict()}, ckpt_path(a.kind, a.scale, q=True))
    print("int", a.kind, a.scale, int_eval(a.kind, a.scale, export_net(qn)), flush=True)


# ------------------------------------------------------------ integer engine


def export_net(qn):
    """The integer network of a QNet: per layer (w int [co, ci, 3, 3], bias,
    Mp, Mn, sh, q_out); F (the residual's fractional bits)."""
    net = copy.deepcopy(qn.net).cpu().double()
    convs = [m for m in net.body if isinstance(m, nn.Conv2d)]
    prelus = [m for m in net.body if isinstance(m, nn.PReLU)]
    s_in = torch.full((net.c,), 1.0 / 255, dtype=torch.float64)
    q_in = 255
    layers = []
    for i, conv in enumerate(convs):
        W = conv.weight.detach().double()
        wf = W * s_in.view(1, -1, 1, 1)
        sw = (wf.abs().amax(dim=(1, 2, 3)) / 127).clamp_min(1e-30)
        wq = torch.floor(wf / sw.view(-1, 1, 1, 1) + 0.5).clamp(-127, 127).long()
        b = torch.floor(conv.bias.detach().double() / sw + 0.5).long()
        # no accumulation order can overflow i32
        room = (1 << 31) - 1 - wq.abs().sum(dim=(1, 2, 3)) * q_in
        assert (room > 0).all(), "accumulator bound"
        b = torch.maximum(torch.minimum(b, room - 1), -(room - 1))
        if i < len(prelus):
            slope = prelus[i].weight.detach().double().cpu()
            s_out = qn.a_s[i].detach().double().cpu().abs() + 1e-12
            # a step finer than the accumulator's buys nothing: keep M in range
            s_out = torch.maximum(s_out, sw * torch.clamp(slope.abs(), min=1.0) / 0.25)
            mp = sw / s_out
            mn = mp * slope
            mmax = torch.maximum(mp.abs(), mn.abs())
            sh = torch.clamp(torch.floor(torch.log2(MMAX / mmax)), 16, 30).long()
            Mp = torch.floor(mp * 2.0 ** sh + 0.5).long()
            Mn = torch.floor(mn * 2.0 ** sh + 0.5).long()
            assert Mp.abs().max() <= MMAX and Mn.abs().max() <= MMAX
            layers.append(dict(w=wq, b=b, mp=Mp, mn=Mn, sh=sh, q=qn.q))
            s_in, q_in = s_out, qn.q
        else:
            fb = next(f for f in range(8, -1, -1) if (sw * 255 * 2 ** f).max() <= 0.25)
            m = sw * 255 * 2 ** fb
            sh = torch.clamp(torch.floor(torch.log2(MMAX / m)), 16, 30).long()
            Mo = torch.floor(m * 2.0 ** sh + 0.5).long()
            assert Mo.abs().max() <= MMAX
            layers.append(dict(w=wq, b=b, mp=Mo, mn=Mo, sh=sh, q=0))
    return dict(c=net.c, feat=net.feat, convs=net.convs, scale=net.scale, fbits=fb, layers=layers)


def bilinear_int(xq, s):
    """The integer skip: xq (N, C, H, W) u8 values (float64) -> the
    half-pixel bilinear upscale in units of 1/(4 s^2) of a u8 step."""
    def taps(n):
        o = torch.arange(n * s, dtype=torch.long)
        num = torch.clamp(2 * o + 1 - s, min=0)
        i0 = torch.clamp(num // (2 * s), max=n - 1)
        fr = num - (num // (2 * s)) * (2 * s)
        i1 = torch.clamp(i0 + 1, max=n - 1)
        return i0, i1, fr
    N, C, H, W = xq.shape
    y0, y1, fy = taps(H)
    x0, x1, fx = taps(W)
    d = xq.device
    y0, y1, fy, x0, x1, fx = (t.to(d) for t in (y0, y1, fy, x0, x1, fx))
    fx, fy = fx.double().view(1, 1, 1, -1), fy.double().view(1, 1, -1, 1)
    top = (2 * s - fx) * xq[:, :, y0][:, :, :, x0] + fx * xq[:, :, y0][:, :, :, x1]
    bot = (2 * s - fx) * xq[:, :, y1][:, :, :, x0] + fx * xq[:, :, y1][:, :, :, x1]
    return (2 * s - fy) * top + fy * bot


def int_run(p, xq, dev="cuda"):
    """The integer engine on u8 input (N, C, H, W, any int dtype) -> u8
    output (N, C, Hs, Ws), exactly as the Rust engine: float64 holds every
    accumulator exactly (|acc| < 2^31, |acc * M| < 2^45)."""
    with torch.backends.cudnn.flags(enabled=False):
        x = xq.to(dev).double()
        a = x
        for L in p["layers"]:
            w = L["w"].to(dev).double()
            acc = F.conv2d(F.pad(a, (1, 1, 1, 1), mode="replicate"), w, L["b"].to(dev).double())
            sh = L["sh"].to(dev).double().view(1, -1, 1, 1)
            mp = L["mp"].to(dev).double().view(1, -1, 1, 1)
            mn = L["mn"].to(dev).double().view(1, -1, 1, 1)
            m = torch.where(acc >= 0, mp, mn)
            y = torch.floor((acc * m + 2.0 ** (sh - 1)) / 2.0 ** sh)
            if L["q"]:
                a = y.clamp(-L["q"], L["q"])
            else:
                r = y
        s = p["scale"]
        r = F.pixel_shuffle(r, s)
        E = int(round(math.log2(4 * s * s)))
        fb = p["fbits"]
        G = max(E, fb)
        tot = bilinear_int(x, s) * 2.0 ** (G - E) + r * 2.0 ** (G - fb)
        return torch.floor((tot + 2.0 ** (G - 1)) / 2.0 ** G).clamp(0, 255).to(torch.uint8)


def int_eval(kind, scale, p):
    outs = []
    for lr, _ in eval_windows(kind, scale):
        x = torch.from_numpy(lr.copy()).permute(2, 0, 1)[None]
        outs.append(int_run(p, x)[0].permute(1, 2, 0).cpu().numpy())
    return scores(kind, scale, outs)


def ref_input(c, w=37, h=29):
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
    """sr_weights.bin: "ACSR" u32 version 2, u32 count, then per net: u8 kind,
    u8 scale, u8 channels, u8 feat, u8 convs, u8 F (residual fraction bits),
    u8[2] 0; then per conv: u16 Q (the output clamp; 0 on the last conv),
    u16 0, i8 weights [ky][kx][cin][cout], i32 bias [cout], i16 Mp [cout],
    i16 Mn [cout], u8 sh [cout].
    sr_ref.bin: "ACSRREF2" u32 count, per net u8 kind, u8 scale, u16 0 and
    the u8 output (H*s x W*s x C) of `ref_input`."""
    nets = []
    for kind in KINDS:
        for s in (2, 4):
            if os.path.exists(ckpt_path(kind, s, q=True)):
                nets.append((kind, s, export_net(load_q(kind, s))))
    wb = bytearray(b"ACSR" + struct.pack("<II", 2, len(nets)))
    rb = bytearray(b"ACSRREF2" + struct.pack("<I", len(nets)))
    for kind, s, p in nets:
        wb += struct.pack("<BBBBBB2x", KINDS[kind], s, p["c"], p["feat"], p["convs"], p["fbits"])
        for L in p["layers"]:
            wb += struct.pack("<HH", L["q"], 0)
            wb += L["w"].permute(2, 3, 1, 0).contiguous().numpy().astype(np.int8).tobytes()
            wb += L["b"].numpy().astype("<i4").tobytes()
            wb += L["mp"].numpy().astype("<i2").tobytes()
            wb += L["mn"].numpy().astype("<i2").tobytes()
            wb += L["sh"].numpy().astype(np.uint8).tobytes()
        x = torch.from_numpy(ref_input(p["c"]))[None]
        y = int_run(p, x, dev="cpu")[0].permute(1, 2, 0).contiguous().numpy()
        rb += struct.pack("<BB2x", KINDS[kind], s) + y.tobytes()
        print(kind, s, "F", p["fbits"], "Q", [L["q"] for L in p["layers"]])
    out = a.out or ROOT
    open(os.path.join(out, "sr_weights.bin"), "wb").write(bytes(wb))
    open(os.path.join(out, "sr_ref.bin"), "wb").write(bytes(rb))
    print("weights", len(wb), "bytes; ref", len(rb), "bytes ->", out)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--kind", default="graphic")
    ap.add_argument("--scale", type=int, default=2)
    ap.add_argument("--iters", type=int, default=0)
    ap.add_argument("--batch", type=int, default=32)
    ap.add_argument("--feat", type=int, default=56)
    ap.add_argument("--convs", type=int, default=4)
    ap.add_argument("--lr", type=float, default=0.0)
    ap.add_argument("--sleep", type=float, default=0.0)
    ap.add_argument("--qat", action="store_true")
    ap.add_argument("--abits", type=int, default=8)
    ap.add_argument("--slr", type=float, default=0.0, help="activation steps' lr / the weights' (0: frozen at calibration)")
    ap.add_argument("--export", action="store_true")
    ap.add_argument("--out", default="")
    ap.add_argument("--tag", default="")
    a = ap.parse_args()
    TAG = a.tag
    if a.export:
        export(a)
    elif a.qat:
        a.iters, a.lr = a.iters or 4000, a.lr or 2e-6
        qat(a)
    else:
        a.iters, a.lr = a.iters or 50000, a.lr or 1e-3
        train(a)
