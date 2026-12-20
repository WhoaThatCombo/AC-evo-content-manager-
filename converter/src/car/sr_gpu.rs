//! The upscaler's GPU path (`car::sr`): the same integer networks as
//! compute shaders (WGSL, through wgpu on DX12 or Vulkan). Integer adds and
//! multiplies are exact on every GPU, the accumulators cannot overflow (the
//! weight file is checked for it) and the requantisation is done in 32-bit
//! pieces that give the CPU's value, so the bytes match the CPU's.
//!
//! One device for the process; every map of a car goes through it, a tile
//! at a time (`TILE` source pixels and the networks' halo; two tiles in
//! flight), so the GPU holds about 30 MB whatever the map size. Any
//! failure - no adapter, device, shader, dispatch or readback - is an error
//! the caller answers by running on the CPU. Each network is checked
//! against the CPU on a small image the first time it runs; a GPU that
//! differs is not used again.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::sr::{nets, residual_cpu, Net};

/// The GPU tile edge (source pixels).
const TILE: usize = 128;
/// Tiles in flight (each its own buffers).
const SLOTS: usize = 2;
/// Uniform block per dispatch (the dynamic offset step).
const PSTEP: u64 = 256;

const SHADER: &str = r#"
struct P {
    ix0: i32, iy0: i32, iw: i32, ih: i32,
    ox0: i32, oy0: i32, ow: i32, oh: i32,
    w: i32, h: i32, cin: i32, cout: i32,
    q: i32, wofs: i32, pofs: i32, pad: i32,
};
@group(0) @binding(0) var<uniform> p: P;
// the layer's input region, planar [ci][y][x]
@group(0) @binding(1) var<storage, read> src: array<i32>;
// its output region, planar [co][y][x]
@group(0) @binding(2) var<storage, read_write> dst: array<i32>;
// weights [group of 8 co][tap][ci] as two vec4 (co 0..3, 4..7)
@group(0) @binding(3) var<storage, read> wts: array<vec4<i32>>;
// per co: bias, Mp, Mn, sh
@group(0) @binding(4) var<storage, read> qp: array<vec4<i32>>;

// (acc + b) * M + 2^(sh-1) >> sh with every step inside i32 (|M| <= 2^14,
// 16 <= sh <= 30, |acc + b| < 2^31)
fn requant(acc: i32, r: vec4<i32>) -> i32 {
    let a = acc + r.x;
    var m = r.y;
    if (a < 0) { m = r.z; }
    let hi = (a >> 16u) * m;
    let lo = (a & 0xffff) * m + (1i << u32(r.w - 1));
    return (hi + (lo >> 16u)) >> u32(r.w - 16);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= p.ow || y >= p.oh) { return; }
    let g = i32(gid.z);
    let gx = p.ox0 + x;
    let gy = p.oy0 + y;
    let plane = p.iw * p.ih;
    var a0 = vec4<i32>(0);
    var a1 = vec4<i32>(0);
    var wi = p.wofs + g * 18 * p.cin;
    for (var ky = 0; ky < 3; ky++) {
        let ry = clamp(gy + ky - 1, 0, p.h - 1) - p.iy0;
        for (var kx = 0; kx < 3; kx++) {
            let rx = clamp(gx + kx - 1, 0, p.w - 1) - p.ix0;
            var si = ry * p.iw + rx;
            for (var ci = 0; ci < p.cin; ci++) {
                let v = src[si];
                a0 += v * wts[wi];
                a1 += v * wts[wi + 1];
                si += plane;
                wi += 2;
            }
        }
    }
    let o = y * p.ow + x;
    let op = p.ow * p.oh;
    for (var j = 0; j < 8; j++) {
        let co = g * 8 + j;
        if (co >= p.cout) { break; }
        var acc = a0[j & 3];
        if (j >= 4) { acc = a1[j & 3]; }
        var v = requant(acc, qp[p.pofs + co]);
        if (p.q > 0) { v = clamp(v, -p.q, p.q); }
        dst[co * op + o] = v;
    }
}
"#;

struct Slot {
    a: wgpu::Buffer,
    /// the other activation buffer (held by the bind groups too)
    _b: wgpu::Buffer,
    out: wgpu::Buffer,
    read: wgpu::Buffer,
    params: wgpu::Buffer,
    /// (a -> b), (b -> a), (a -> out), (b -> out)
    groups: [wgpu::BindGroup; 4],
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    /// per net, per layer: (weight offset, parameter offset) in vec4s
    offs: Vec<Vec<(u32, u32)>>,
    name: String,
    slots: Mutex<Vec<Slot>>,
    /// per net: checked against the CPU (None: not yet)
    checked: Mutex<Vec<Option<bool>>>,
    /// errors wgpu reported outside a scope
    lost: Arc<Mutex<Option<String>>>,
}

fn wait<F: std::future::Future>(f: F) -> F::Output {
    pollster::block_on(f)
}

/// Run `f` catching wgpu's validation and internal errors (and panics).
fn scoped<T>(dev: &wgpu::Device, f: impl FnOnce() -> T) -> Result<T, String> {
    let v = dev.push_error_scope(wgpu::ErrorFilter::Validation);
    let i = dev.push_error_scope(wgpu::ErrorFilter::Internal);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|_| "the GPU driver layer panicked".to_string());
    let ie = wait(i.pop());
    let ve = wait(v.pop());
    if let Some(e) = ve.or(ie) {
        return Err(format!("GPU error: {}", first_line(&e.to_string())));
    }
    r
}

/// An error's text on one line.
fn first_line(s: &str) -> String {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" / ").chars().take(200).collect()
}

fn init() -> Result<Gpu, String> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    // DX12 or Vulkan (WGPU_BACKEND=dx12 / vulkan picks one: tests run both)
    let ours = wgpu::Backends::DX12 | wgpu::Backends::VULKAN;
    desc.backends = wgpu::Backends::from_env().map_or(ours, |b| b & ours);
    desc.flags = wgpu::InstanceFlags::empty();
    let inst = wgpu::Instance::new(desc);
    let opts = wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() };
    let adapter = wait(inst.request_adapter(&opts)).map_err(|_| "no GPU adapter".to_string())?;
    let info = adapter.get_info();
    if info.device_type == wgpu::DeviceType::Cpu {
        return Err(format!("only a software adapter ({})", info.name));
    }
    let name = format!("{}, {:?}", info.name.trim(), info.backend);
    // what the shader needs is well inside the downlevel limits
    let limits = wgpu::Limits::downlevel_defaults();
    let (device, queue) = wait(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("aceconv sr"),
        required_features: wgpu::Features::empty(),
        required_limits: limits,
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    })).map_err(|e| format!("{name}: no device ({})", first_line(&e.to_string())))?;
    let lost = Arc::new(Mutex::new(None::<String>));
    let l2 = lost.clone();
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        let mut g = l2.lock().unwrap();
        if g.is_none() {
            *g = Some(first_line(&e.to_string()));
        }
    }));
    let l3 = lost.clone();
    device.set_device_lost_callback(move |_, msg| {
        let mut g = l3.lock().unwrap();
        if g.is_none() {
            *g = Some(format!("device lost: {}", first_line(&msg)));
        }
    });
    let built = scoped(&device, || build(&device, &queue))?;
    let (pipeline, offs, slots) = built?;
    let n = nets().len();
    Ok(Gpu { device, queue, pipeline, offs, name, slots: Mutex::new(slots), checked: Mutex::new(vec![None; n]), lost })
}

/// (largest activation buffer, largest output buffer) in bytes.
fn buffer_sizes() -> (u64, u64) {
    let mut act = 0usize;
    let mut out = 0usize;
    for n in nets() {
        let side = TILE + 2 * n.layers.len();
        for l in &n.layers {
            act = act.max(side * side * l.cin.max(if l.q > 0 { l.cout } else { 0 }));
        }
        out = out.max(TILE * TILE * n.layers.last().map_or(0, |l| l.cout));
    }
    (act as u64 * 4, out as u64 * 4)
}

type Built = (wgpu::ComputePipeline, Vec<Vec<(u32, u32)>>, Vec<Slot>);

fn build(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Built, String> {
    use wgpu::util::DeviceExt;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("sr"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
    let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sr"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: std::num::NonZeroU64::new(64) },
                count: None,
            },
            storage(1, true),
            storage(2, false),
            storage(3, true),
            storage(4, true),
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("sr"), bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("sr"),
        layout: Some(&layout),
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    // every network's weights and requantisation, once
    let (mut wts, mut qp): (Vec<i32>, Vec<i32>) = (Vec::new(), Vec::new());
    let mut offs = Vec::new();
    for n in nets() {
        let mut lo = Vec::new();
        for l in &n.layers {
            lo.push(((wts.len() / 4) as u32, (qp.len() / 4) as u32));
            for g in 0..l.co8() / 8 {
                for t in 0..9 {
                    for ci in 0..l.cin {
                        for j in 0..8 {
                            let co = g * 8 + j;
                            wts.push(if co < l.cout { l.w[(t * l.cin + ci) * l.cout + co] as i32 } else { 0 });
                        }
                    }
                }
            }
            for co in 0..l.co8() {
                qp.extend(if co < l.cout { [l.b[co], l.mp[co], l.mn[co], l.sh[co] as i32] } else { [0, 0, 0, 16] });
            }
        }
        offs.push(lo);
    }
    let bytes = |v: &[i32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let wbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("sr weights"), contents: &bytes(&wts), usage: wgpu::BufferUsages::STORAGE });
    let qbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("sr requant"), contents: &bytes(&qp), usage: wgpu::BufferUsages::STORAGE });
    let (act, out) = buffer_sizes();
    let depth = nets().iter().map(|n| n.layers.len()).max().unwrap_or(0) as u64;
    let mut slots = Vec::new();
    for _ in 0..SLOTS {
        let mk = |size: u64, usage: wgpu::BufferUsages| device.create_buffer(&wgpu::BufferDescriptor { label: Some("sr"), size, usage, mapped_at_creation: false });
        let st = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let (a, b) = (mk(act, st), mk(act, st));
        let o = mk(out, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let read = mk(out, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let params = mk(PSTEP * depth, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let group = |s: &wgpu::Buffer, d: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sr"),
                layout: &bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &params, offset: 0, size: std::num::NonZeroU64::new(64) }) },
                    wgpu::BindGroupEntry { binding: 1, resource: s.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: d.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wbuf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: qbuf.as_entire_binding() },
                ],
            })
        };
        let groups = [group(&a, &b), group(&b, &a), group(&a, &o), group(&b, &o)];
        slots.push(Slot { a, _b: b, out: o, read, params, groups });
    }
    let _ = queue;
    Ok((pipeline, offs, slots))
}

static GPU: OnceLock<Result<Gpu, String>> = OnceLock::new();

fn gpu() -> Result<&'static Gpu, String> {
    GPU.get_or_init(|| {
        if fault("init") {
            return Err("no GPU adapter (ACECONV_SR_GPU_FAULT)".into());
        }
        std::panic::catch_unwind(init).unwrap_or_else(|_| Err("the GPU driver layer panicked".into()))
    }).as_ref().map_err(|e| e.clone())
}

/// dev: ACECONV_SR_GPU_FAULT=init (no adapter) or dispatch (an invalid
/// dispatch), to exercise the fallback to the CPU
fn fault(what: &str) -> bool {
    std::env::var("ACECONV_SR_GPU_FAULT").is_ok_and(|v| v == what)
}

/// Whether there is a usable device (starting it if need be).
pub fn available() -> Result<(), String> {
    gpu().map(|_| ())
}

/// The device's name and backend, once started.
pub fn name() -> Option<String> {
    GPU.get().and_then(|g| g.as_ref().ok()).map(|g| g.name.clone())
}

/// A tile: source rectangle (x0, y0, x1, y1).
type Tile = (usize, usize, usize, usize);

/// Run `net` over `src` (u8, `w` x `h` x `net.c`), handing each tile's
/// residual (rows x columns x cout, as `sr::residual_cpu` gives it) to
/// `sink` in some order. Err: nothing more should run on this GPU.
pub fn run(net: &Net, src: &[u8], w: usize, h: usize, sink: &mut dyn FnMut(Tile, &[i32])) -> Result<(), String> {
    let g = gpu()?;
    let ni = net.index();
    let ok = g.checked.lock().unwrap()[ni];
    match ok {
        Some(true) => {}
        Some(false) => return Err("the GPU's results differed from the CPU's".into()),
        None => {
            let same = self_test(g, net)?;
            g.checked.lock().unwrap()[ni] = Some(same);
            if !same {
                return Err(format!("{}: results differed from the CPU's on the self-test", g.name));
            }
        }
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| g.tiles(net, src, w, h, sink))).unwrap_or_else(|_| Err(format!("{}: the GPU driver layer panicked", g.name)))
}

/// A small image through the GPU and the CPU (a seam of tiles inside it).
fn self_test(g: &Gpu, net: &Net) -> Result<bool, String> {
    let (w, h) = (TILE + 21, 19);
    let src: Vec<u8> = (0..w * h * net.c).map(|i| ((i * 2654435761usize) >> 9) as u8 ^ if (i / 7) % 3 == 0 { 0xff } else { 0 }).collect();
    let mut same = true;
    g.tiles(net, &src, w, h, &mut |(x0, y0, x1, y1), res| {
        same &= residual_cpu(net, &src, w, h, x0, y0, x1, y1) == res;
    })?;
    Ok(same)
}

impl Gpu {
    fn check_lost(&self) -> Result<(), String> {
        match self.lost.lock().unwrap().clone() {
            Some(e) => Err(format!("{}: {e}", self.name)),
            None => Ok(()),
        }
    }

    fn tiles(&self, net: &Net, src: &[u8], w: usize, h: usize, sink: &mut dyn FnMut(Tile, &[i32])) -> Result<(), String> {
        self.check_lost()?;
        let slots = self.slots.lock().unwrap();
        let ni = net.index();
        let cout = net.layers.last().map_or(0, |l| l.cout);
        let tiles: Vec<Tile> = (0..h.div_ceil(TILE)).flat_map(|ty| (0..w.div_ceil(TILE)).map(move |tx| (tx * TILE, ty * TILE, (tx * TILE + TILE).min(w), (ty * TILE + TILE).min(h)))).collect();
        let mut pending: VecDeque<(Tile, usize, wgpu::SubmissionIndex)> = VecDeque::new();
        let mut res: Vec<i32> = Vec::new();
        for (i, &t) in tiles.iter().enumerate() {
            if pending.len() == SLOTS {
                let (pt, ps, idx) = pending.pop_front().unwrap();
                self.collect(&slots[ps], pt, idx, cout, &mut res)?;
                sink(pt, &res);
            }
            let si = i % SLOTS;
            let idx = scoped(&self.device, || self.submit(&slots[si], net, ni, src, w, h, t))?;
            pending.push_back((t, si, idx));
        }
        while let Some((pt, ps, idx)) = pending.pop_front() {
            self.collect(&slots[ps], pt, idx, cout, &mut res)?;
            sink(pt, &res);
        }
        self.check_lost()
    }

    /// Upload one tile's source region and queue the network over it.
    #[allow(clippy::too_many_arguments)]
    fn submit(&self, s: &Slot, net: &Net, ni: usize, src: &[u8], w: usize, h: usize, (x0, y0, x1, y1): Tile) -> wgpu::SubmissionIndex {
        let c = net.c;
        let regs = super::sr::regions(net.layers.len(), w, h, x0, y0, x1, y1);
        let [xa, xb, ya, yb] = regs[0].0;
        let mut up: Vec<u8> = Vec::with_capacity((xb - xa) * (yb - ya) * c * 4);
        for k in 0..c {
            for y in ya..yb {
                for x in xa..xb {
                    up.extend_from_slice(&(src[(y * w + x) * c + k] as i32).to_le_bytes());
                }
            }
        }
        self.queue.write_buffer(&s.a, 0, &up);
        let mut params = vec![0u8; (PSTEP as usize) * net.layers.len()];
        for (li, (l, ([xa, xb, ya, yb], [nxa, nxb, nya, nyb]))) in net.layers.iter().zip(&regs).enumerate() {
            let (wo, po) = self.offs[ni][li];
            let d = [*xa, *ya, xb - xa, yb - ya, *nxa, *nya, nxb - nxa, nyb - nya, w, h, l.cin, l.cout].map(|x| x as i32);
            let v: Vec<i32> = d.into_iter().chain([l.q, wo as i32, po as i32, 0]).collect();
            for (k, x) in v.iter().enumerate() {
                params[li * PSTEP as usize + k * 4..][..4].copy_from_slice(&x.to_le_bytes());
            }
        }
        self.queue.write_buffer(&s.params, 0, &params);
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("sr") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("sr"), timestamp_writes: None });
            pass.set_pipeline(&self.pipeline);
            let last = net.layers.len() - 1;
            for (li, (l, (_, [nxa, nxb, nya, nyb]))) in net.layers.iter().zip(&regs).enumerate() {
                let g = match (li % 2, li == last) {
                    (0, false) => 0,
                    (_, false) => 1,
                    (0, true) => 2,
                    (_, true) => 3,
                };
                let off = (li as u64 * PSTEP) as u32 + fault("dispatch") as u32 * 4;
                pass.set_bind_group(0, &s.groups[g], &[off]);
                pass.dispatch_workgroups((nxb - nxa).div_ceil(8) as u32, (nyb - nya).div_ceil(8) as u32, (l.co8() / 8) as u32);
            }
        }
        let n = ((x1 - x0) * (y1 - y0) * net.layers[net.layers.len() - 1].cout * 4) as u64;
        enc.copy_buffer_to_buffer(&s.out, 0, &s.read, 0, n);
        self.queue.submit([enc.finish()])
    }

    /// Wait for a tile and read its residual back (rows x columns x cout).
    fn collect(&self, s: &Slot, (x0, y0, x1, y1): Tile, idx: wgpu::SubmissionIndex, cout: usize, res: &mut Vec<i32>) -> Result<(), String> {
        let (tw, th) = (x1 - x0, y1 - y0);
        let n = (tw * th * cout * 4) as u64;
        let done = Arc::new(Mutex::new(None));
        let d2 = done.clone();
        s.read.map_async(wgpu::MapMode::Read, 0..n, move |r| *d2.lock().unwrap() = Some(r));
        self.device.poll(wgpu::PollType::Wait { submission_index: Some(idx), timeout: Some(Duration::from_secs(20)) }).map_err(|e| format!("{}: {}", self.name, first_line(&e.to_string())))?;
        match done.lock().unwrap().take() {
            Some(Ok(())) => {}
            Some(Err(e)) => return Err(format!("{}: readback failed ({e})", self.name)),
            None => return Err(format!("{}: readback never finished", self.name)),
        }
        {
            let view = s.read.get_mapped_range(0..n).map_err(|e| format!("{}: {e}", self.name))?;
            let plane = tw * th;
            res.clear();
            res.resize(plane * cout, 0);
            for (i, c) in view.chunks_exact(4).enumerate() {
                let (co, p) = (i / plane, i % plane);
                res[p * cout + co] = i32::from_le_bytes(c.try_into().unwrap());
            }
        }
        s.read.unmap();
        self.check_lost()
    }
}
