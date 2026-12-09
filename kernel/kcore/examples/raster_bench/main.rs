//! native timing of kcore::raster on a `brep mesh --out` file (baked, or instanced with `--instanced`): raster_bench FILE.mesh [W H]
//! Reports, per phase (bin triangles, bin edges, triangles, shading, edges), the mean over 6 views of the fastest of 9
//! repetitions (robust to a busy machine), on one thread.
use kcore::raster::*;
use std::time::Instant;
mod kins;

// ---- self-sampling profiler (PROF=1): SIGPROF every 100 us of CPU time records the interrupted instruction
// pointer; addresses are printed relative to the executable's load base, for `addr2line -f -i -e`.
mod prof {
    use std::sync::atomic::{AtomicUsize, Ordering};
    pub static N: AtomicUsize = AtomicUsize::new(0);
    pub static mut PC: [usize; 1 << 20] = [0; 1 << 20];
    #[repr(C)]
    struct SigAction { handler: usize, mask: [u64; 16], flags: i32, restorer: usize }
    #[repr(C)]
    struct ITimer { iv_s: i64, iv_us: i64, v_s: i64, v_us: i64 }
    unsafe extern "C" {
        fn sigaction(sig: i32, act: *const SigAction, old: *mut SigAction) -> i32;
        fn setitimer(which: i32, new: *const ITimer, old: *mut ITimer) -> i32;
    }
    extern "C" fn on_prof(_sig: i32, _info: usize, uc: *const u8) {
        // x86_64 glibc ucontext_t: uc_mcontext.gregs at byte 40, REG_RIP = 16
        let rip = unsafe { *(uc.add(40 + 16 * 8) as *const usize) };
        let i = N.fetch_add(1, Ordering::Relaxed);
        if i < 1 << 20 { unsafe { PC[i] = rip; } }
    }
    pub fn start() {
        const SA_SIGINFO: i32 = 4;
        const SA_RESTART: i32 = 0x1000_0000;
        let act = SigAction { handler: on_prof as *const () as usize, mask: [0; 16], flags: SA_SIGINFO | SA_RESTART, restorer: 0 };
        unsafe {
            sigaction(27, &act, std::ptr::null_mut());
            setitimer(2, &ITimer { iv_s: 0, iv_us: 100, v_s: 0, v_us: 100 }, std::ptr::null_mut());
        }
    }
    pub fn dump(path: &str) {
        unsafe { setitimer(2, &ITimer { iv_s: 0, iv_us: 0, v_s: 0, v_us: 0 }, std::ptr::null_mut()); }
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let exe = std::fs::read_link("/proc/self/exe").unwrap();
        let base = maps.lines().find(|l| l.ends_with(exe.to_str().unwrap())).map(|l| usize::from_str_radix(l.split('-').next().unwrap(), 16).unwrap()).unwrap();
        let n = N.load(Ordering::Relaxed).min(1 << 20);
        let mut out = String::new();
        for i in 0..n { out += &format!("{:x}\n", unsafe { PC[i] }.wrapping_sub(base)); }
        std::fs::write(path, out).unwrap();
    }
}

/// the file's blocks: vertex/triangle/face columns of the mesh (level 0) and of each detail level, with each level's error
struct Block { v: Vec<f64>, t: Vec<u32>, face: Vec<u32>, err: f64, nrm_at: usize }

fn read_blocks(b: &[u8]) -> (Vec<Block>, usize, f64, f64) {
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let blk = |o: usize, err: f64| {
        let (nv, nt) = (u(o) as usize, u(o + 4) as usize);
        let p = o + 8;
        let v = (0..3 * nv).map(|i| f(p + 4 * i) as f64).collect();
        let t = (0..3 * nt).map(|i| u(p + 12 * nv + 4 * i)).collect();
        let face = (0..nt).map(|i| u(p + 12 * nv + 12 * nt + 4 * i)).collect();
        (Block { v, t, face, err, nrm_at: 0 }, p + 12 * nv + 16 * nt)
    };
    let (b0, mut off) = blk(0, 0.0);
    let mut out = vec![b0];
    if off + 12 <= b.len() && &b[off..off + 4] == b"LODS" {
        let nl = u(off + 8) as usize;
        off += 12;
        for _ in 0..nl { let (l, e) = blk(off + 4, f(off) as f64); out.push(l); off = e; }
    }
    (out, off, 0.0, 0.0)
}


/// CPU time of this thread in seconds (immune to the other processes sharing the cores, unlike wall time)
fn cpu() -> f64 {
    #[repr(C)] struct Ts { s: i64, ns: i64 }
    unsafe extern "C" { fn clock_gettime(id: i32, ts: *mut Ts) -> i32; }
    let mut t = Ts { s: 0, ns: 0 };
    unsafe { clock_gettime(3, &mut t); }
    t.s as f64 + t.ns as f64 * 1e-9
}

/// what one thread needs for its chunk: capacities of its records, segments and vertex cache
pub struct Caps { pub rec: usize, pub seg: usize, pub vc: usize }

/// one chunk's binning output and vertex cache (the page's per-thread buffers)
pub struct Ch { rec: Vec<Rec>, start: Vec<u32>, list: Vec<u32>, need: u32, seg: Vec<Seg>, sstart: Vec<u32>, slist: Vec<u32>, sneed: u32, vc: Vec<Vtx> }
impl Ch {
    fn new(c: &Caps, ntl: usize) -> Ch {
        Ch { rec: vec![Rec::default(); c.rec + 1], start: vec![0; ntl + 1], list: vec![0; 8 * c.rec + 1024], need: 0, seg: vec![Seg::default(); c.seg], sstart: vec![0; ntl + 1], slist: vec![0; 8 * c.seg], sneed: 0, vc: vec![Vtx::default(); c.vc] }
    }
    fn bins(&mut self) -> Bins<'_> {
        Bins { rec: &mut self.rec, start: &mut self.start, list: &mut self.list, need: &mut self.need, seg: &mut self.seg, sstart: &mut self.sstart, slist: &mut self.slist, sneed: &mut self.sneed }
    }
    /// bin chunk `i` of `k` with `w`, growing the lists until they hold the frame (as the page does); returns the CPU seconds
    /// of the last attempt for the triangles and for the edges (the scene bins both at once: all in the first)
    fn bin(&mut self, w: &dyn Work, k: usize, i: usize, cam: &Cam) -> (f64, f64) {
        loop {
            let t = w.bin(k, i, cam, self);
            if self.need as usize <= self.list.len() && self.sneed as usize <= self.slist.len() { return t; }
            if self.need as usize > self.list.len() { self.list = vec![0; self.need as usize * 5 / 4]; }
            if self.sneed as usize > self.slist.len() { self.slist = vec![0; self.sneed as usize * 5 / 4]; }
        }
    }
}

/// a scene to bin: the baked mesh, or the instanced file
pub trait Work: Sync {
    fn triangles(&self) -> usize;
    fn segments(&self) -> usize;
    /// the capacities of each of `k` chunks
    fn caps(&self, k: usize) -> Vec<Caps>;
    /// phase 1 of chunk `i` of `k`: its bins in `c` (list growth is the caller's); returns the CPU seconds of the triangles and the edges
    fn bin(&self, k: usize, i: usize, cam: &Cam, c: &mut Ch) -> (f64, f64);
}

/// a baked mesh: contiguous triangle and edge ranges per chunk
struct Baked<'a> { m: &'a Mesh<'a>, cls: &'a [Cluster], es: &'a Edges<'a>, nt: usize, nv: usize, ne: usize, nseg: usize }
impl Baked<'_> {
    fn ranges(&self, k: usize) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
        let ncl = self.nt.div_ceil(CL);
        ((0..k).map(|i| ((CL * (ncl * i / k)).min(self.nt), (CL * (ncl * (i + 1) / k)).min(self.nt))).collect(), (0..k).map(|i| (self.ne * i / k, self.ne * (i + 1) / k)).collect())
    }
}
impl Work for Baked<'_> {
    fn triangles(&self) -> usize { self.nt }
    fn segments(&self) -> usize { self.nseg - 64 }
    fn caps(&self, k: usize) -> Vec<Caps> { self.ranges(k).0.iter().map(|&(a, b)| Caps { rec: RECS_PER_TRI * (b - a), seg: self.nseg, vc: self.nv }).collect() }
    fn bin(&self, k: usize, i: usize, cam: &Cam, c: &mut Ch) -> (f64, f64) {
        let (tr, er) = self.ranges(k);
        let t0 = cpu();
        let Ch { rec, start, list, need, seg, sstart, slist, sneed, vc, .. } = c;
        let mut bi = Bins { rec, start, list, need, seg, sstart, slist, sneed };
        bin(self.m, self.cls, cam, vc, &mut bi, tr[i].0, tr[i].1);
        let t1 = cpu();
        bin_edges(self.es, cam, &mut bi, er[i].0, er[i].1);
        (t1 - t0, cpu() - t1)
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let b = std::fs::read(&a[1]).expect("mesh file");
    let (w, h): (u32, u32) = (a.get(2).map_or(800, |s| s.parse().unwrap()), a.get(3).map_or(600, |s| s.parse().unwrap()));
    let f_px = (h as f64 / 2.0) / 0.4f64.tan();
    let nthreads: usize = std::env::var("THREADS").ok().and_then(|x| x.parse().ok()).unwrap_or(4);
    let (ntx, nty) = ((w as usize).div_ceil(TW), (h as usize).div_ceil(TH));
    let ntl = ntx * nty;
    // DIST: the camera distance (the model has diagonal 2 about the origin; 2.5 sees all of it)
    let dist: f64 = std::env::var("DIST").ok().and_then(|x| x.parse().ok()).unwrap_or(2.5);
    let mkcam = |ax: f64, ay: f64, frame: u32, flags: u32| {
        let (cx, sx, cy, sy) = (ax.cos(), ax.sin(), ay.cos(), ay.sin());
        let mut cam = Cam { r: [cy, 0.0, sy, sx * sy, cx, -sx * cy, -cx * sy, sx, cx * cy], t: [0.0, 0.0, -dist], f: f_px, w, h, flags: 1 | 2 | flags, frame, ntx: ntx as u32, nty: nty as u32, look: Look::default() };
        cam.look.bias = 0.004;
        cam
    };
    let level_env = std::env::var("LEVEL").ok().map(|l| l.parse::<usize>().unwrap());
    // the scene: a KINS file as instances (EXPAND=1: placed into one mesh first, the same scene through the baked path), or a
    // baked mesh file
    let (mut flat, kins): (Option<Flat>, Option<kins::Kins>) = if kins::is_kins(&b) {
        let k = kins::load(&b, f_px, level_env);
        if std::env::var("EXPAND").is_ok() { (Some(k.expand()), None) } else { (None, Some(k)) }
    } else { (None, None) };
    if flat.is_none() && kins.is_none() { flat = Some(load_baked(&b, f_px, level_env)); }
    let mode = std::env::var("MODE").unwrap_or_else(|_| "both".into());
    let views = [(0.0f64, 0.0f64), (0.6, -0.5), (-0.6, 0.5), (1.2, 0.8), (0.3, 1.7), (-0.9, -1.1)];
    // the baked pieces borrow from `flat`
    let (m, cls, es);
    let (baked, scene);
    let work: &dyn Work = if let Some(fl) = &flat {
        m = Mesh { v: &fl.v, t: &fl.t, n: &fl.n, c: &fl.c, nc: &fl.nc };
        let mut c = vec![Cluster::default(); fl.nt.div_ceil(CL)];
        clusters(&m, &[], &mut c);
        cls = c;
        es = Edges { p: &fl.ep, e: &fl.ee };
        let ne = fl.ee.len() / EW;
        let nseg = (0..ne).map(|e| fl.ee[EW * e + 1] as usize).sum::<usize>() + 64;
        baked = Baked { m: &m, cls: &cls, es: &es, nt: fl.nt, nv: fl.nv, ne, nseg };
        println!("{} tris (level {} of {}), {} edge segments, {w}x{h}", fl.nt, fl.level, fl.levels, nseg - 64);
        &baked
    } else {
        scene = kins.as_ref().unwrap().work();
        println!("{} tris placed from {} instances of {} parts (level {} of {}), {} edge segments, {w}x{h}", scene.triangles(), scene.instances(), scene.parts(), scene.levels().0, scene.levels().1, scene.segments());
        &scene
    };
    let npx = (w * h) as usize;
    if mode != "mt" {
        // one thread, per phase
        let mut ch = Ch::new(&work.caps(1)[0], ntl);
        let (mut col, mut dep, mut id) = (vec![0u32; npx], vec![0f32; 0], vec![0i32; 0]);
        let mut tt = [0.0f64; 5];
        let mut frame = 0;
        let mut pairs = 0u32;
        if std::env::var("PROF").is_ok() { prof::start(); }
        for &(ax, ay) in &views {
            let mut best = [f64::MAX; 5];
            for _ in 0..9 {
                frame += 1;
                let cam = mkcam(ax, ay, frame, kins_flags(&kins));
                let (tb, eb) = ch.bin(work, 1, 0, &cam);
                pairs = ch.need;
                let bi = ch.bins();
                let chs = [bi];
                let mut fr = Frame { color: &mut col, depth: &mut dep, id: &mut id };
                // all, without edges, triangles only (the rest is the background fill)
                let mut run = |flags: u32| { let c = Cam { flags: cam.flags | flags, ..cam }; let t = cpu(); for tile in 0..ntl { draw_tile(&c, &chs, &mut fr, tile); } cpu() - t };
                let (all, noedge, tris) = (run(0), run(NO_EDGES), run(NO_EDGES | NO_SHADE));
                best[0] = best[0].min(tb);
                best[1] = best[1].min(eb);
                best[2] = best[2].min(tris);
                best[3] = best[3].min((noedge - tris).max(0.0));
                best[4] = best[4].min((all - noedge).max(0.0));
            }
            for k in 0..5 { tt[k] += best[k] / views.len() as f64; }
        }
        if let Ok(p) = std::env::var("PROF") { prof::dump(&p); }
        if let Ok(p) = std::env::var("DUMP") {
            let cam = mkcam(0.6, -0.5, 77, kins_flags(&kins));
            ch.bin(work, 1, 0, &cam);
            let chs = [ch.bins()];
            let mut fr = Frame { color: &mut col, depth: &mut dep, id: &mut id };
            for tile in 0..ntl { draw_tile(&cam, &chs, &mut fr, tile); }
            // DUMP=file writes the frame; with the file present, it is compared instead: the number of pixels that differ
            match std::fs::read(&p) {
                Ok(old) => {
                    let diff: Vec<u32> = col.iter().zip(old.chunks(4)).filter(|(x, o)| x.to_le_bytes() != **o).map(|(x, o)| x.to_le_bytes().iter().zip(o.iter()).map(|(a, b)| (*a as i32 - *b as i32).unsigned_abs()).max().unwrap()).collect();
                    println!("frame differs from {p} in {} pixels (largest channel difference {})", diff.len(), diff.iter().max().unwrap_or(&0));
                }
                Err(_) => std::fs::write(p, col.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).unwrap(),
            }
        }
        println!("one thread CPU time, ms per frame (best of 9, mean of 6 views): bin tris {:.2}, bin edges {:.2}, tris {:.2}, shade {:.2}, edges {:.2}; {pairs} triangle-tile pairs (last view){}", tt[0] * 1e3, tt[1] * 1e3, tt[2] * 1e3, tt[3] * 1e3, tt[4] * 1e3, if kins.is_some() { " (instanced scene: edges are binned with the triangles)" } else { "" });
    }
    if mode != "st" { mt(work, &mkcam, kins_flags(&kins), &views, nthreads, ntl, npx); }
}

/// `Cam::flags` of the instanced scene's frames
fn kins_flags(k: &Option<kins::Kins>) -> u32 { if k.is_some() { KEYED_EDGES } else { 0 } }

/// a baked mesh ready for the renderer (the page's preparation: draw order, renumbered vertices, normals)
pub struct Flat { pub nv: usize, pub nt: usize, pub v: Vec<f64>, pub t: Vec<u32>, pub n: Vec<f64>, pub c: Vec<f32>, pub nc: Vec<i16>, pub ep: Vec<f32>, pub ee: Vec<u32>, pub level: usize, pub levels: usize }

/// the baked file's detail level (the coarsest whose error projected at the nearest point of the model stays within a pixel:
/// model scaled to diagonal 2 at distance 2.5, so the nearest point is about 1.5 away) as a `Flat`
fn load_baked(b: &[u8], f_px: f64, level_env: Option<usize>) -> Flat {
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let (mut blocks, mut off, _, _) = read_blocks(b);
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for i in 0..blocks[0].v.len() / 3 { for k in 0..3 { lo[k] = lo[k].min(blocks[0].v[3 * i + k]); hi[k] = hi[k].max(blocks[0].v[3 * i + k]); } }
    let s = 2.0 / ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    let level = match level_env {
        Some(l) => l.min(blocks.len() - 1),
        None => (1..blocks.len()).filter(|&i| blocks[i].err * s * f_px / 1.5 <= 1.0).last().unwrap_or(0),
    };
    // sections
    let (mut nrm_at, mut ep, mut ee): (Option<usize>, Vec<f32>, Vec<u32>) = (None, vec![], vec![]);
    while off + 8 <= b.len() {
        let (tag, len) = (&b[off..off + 4], u(off + 4) as usize);
        if tag == b"NRML" { nrm_at = Some(off + 8); }
        if tag == b"EDGE" {
            let (np, ne) = (u(off + 8) as usize, u(off + 12) as usize);
            ep = (0..3 * np).map(|i| f32::from_le_bytes(b[off + 16 + 4 * i..off + 20 + 4 * i].try_into().unwrap())).collect();
            for k in 0..3 * np { ep[k] = ((ep[k] as f64 - (lo[k % 3] + hi[k % 3]) / 2.0) * s) as f32; }
            let q = off + 16 + 12 * np;
            for e in 0..ne { ee.extend([u(q + 24 * e), u(q + 24 * e + 4), u(q + 24 * e + 8), 0x00d2_d2ff, 0, 0, 0, 0]); }
        }
        off += 8 + len;
    }
    edge_bounds(&ep, &mut ee);
    // NOBOUNDS=1: every edge's sphere covers everything (no edge is rejected from its sphere), to measure the rejection
    if std::env::var("NOBOUNDS").is_ok() { for w in ee.chunks_mut(EW) { w[7] = 1e30f32.to_bits(); } }
    let mut at = nrm_at;
    for bl in blocks.iter_mut() { if let Some(x) = at { bl.nrm_at = x; at = Some(x + 18 * bl.t.len() / 3); } }
    let bl = &blocks[level];
    let (nv, nt) = (bl.v.len() / 3, bl.t.len() / 3);
    let v: Vec<f64> = (0..3 * nv).map(|i| (bl.v[i] - (lo[i % 3] + hi[i % 3]) / 2.0) * s).collect();
    let (mut keys, mut perm) = (vec![0u128; nt], vec![0u32; nt]);
    if std::env::var("NOORDER").is_ok() { for k in 0..nt { perm[k] = k as u32; } } else { order(&v, &bl.t, &bl.face, &mut keys, &mut perm); }
    let mut t: Vec<u32> = (0..3 * nt).map(|i| bl.t[3 * perm[i / 3] as usize + i % 3]).collect();
    let (mut vnew, mut vold) = (vec![0u32; nv], vec![0u32; nv]);
    renumber(&mut t, &mut vnew, &mut vold);
    let v: Vec<f64> = (0..3 * nv).map(|i| v[3 * vold[i / 3] as usize + i % 3]).collect();
    let n = normals(&v, &t);
    let nc: Vec<i16> = if nrm_at.is_some() {
        let q = bl.nrm_at;
        let raw: Vec<i16> = (0..9 * nt).map(|i| i16::from_le_bytes(b[q + 2 * i..q + 2 * i + 2].try_into().unwrap())).collect();
        (0..9 * nt).map(|i| raw[9 * perm[i / 9] as usize + i % 9]).collect()
    } else { vec![] };
    Flat { nv, nt, v, t, n, c: vec![0.7f32; 3 * nt], nc, ep, ee, level, levels: blocks.len() - 1 }
}

/// the unit normal of every triangle
pub fn normals(v: &[f64], t: &[u32]) -> Vec<f64> {
    let nt = t.len() / 3;
    let mut n = vec![0.0; 3 * nt];
    for k in 0..nt {
        let (a, b, c) = (3 * t[3 * k] as usize, 3 * t[3 * k + 1] as usize, 3 * t[3 * k + 2] as usize);
        let (u, q) = ([v[b] - v[a], v[b + 1] - v[a + 1], v[b + 2] - v[a + 2]], [v[c] - v[a], v[c + 1] - v[a + 1], v[c + 2] - v[a + 2]]);
        let x = [u[1] * q[2] - u[2] * q[1], u[2] * q[0] - u[0] * q[2], u[0] * q[1] - u[1] * q[0]];
        let l = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        if l > 0.0 { n[3 * k..3 * k + 3].copy_from_slice(&[x[0] / l, x[1] / l, x[2] / l]); }
    }
    n
}

/// raw pointer that may cross threads (each thread writes its own chunk or tiles; the barriers order the phases)
struct P<T>(*mut T);
impl<T> Clone for P<T> { fn clone(&self) -> Self { *self } }
impl<T> Copy for P<T> {}
impl<T> P<T> { fn get(self) -> *mut T { self.0 } }
unsafe impl<T> Send for P<T> {}
unsafe impl<T> Sync for P<T> {}

/// the bins of every chunk (aliasing views: phase 2 only reads them)
unsafe fn all_bins<'a>(p: P<Ch>, n: usize) -> Vec<Bins<'a>> {
    use std::slice::from_raw_parts_mut as sm;
    (0..n).map(|k| unsafe { let c = &mut *p.get().add(k); Bins { rec: sm(c.rec.as_mut_ptr(), c.rec.len()), start: sm(c.start.as_mut_ptr(), c.start.len()), list: sm(c.list.as_mut_ptr(), c.list.len()), need: &mut *(&mut c.need as *mut u32), seg: sm(c.seg.as_mut_ptr(), c.seg.len()), sstart: sm(c.sstart.as_mut_ptr(), c.sstart.len()), slist: sm(c.slist.as_mut_ptr(), c.slist.len()), sneed: &mut *(&mut c.sneed as *mut u32) } }).collect()
}

/// the page's pipeline on `nthreads` threads: each bins its chunk, barrier, tiles taken from a shared counter, barrier; then
/// the copy-out (a memcpy of the frame, as the page does into its ImageData)
fn mt(work: &dyn Work, mkcam: &(dyn Fn(f64, f64, u32, u32) -> Cam + Sync), extra: u32, views: &[(f64, f64)], nthreads: usize, ntl: usize, npx: usize) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Barrier, Mutex};
    let mut chs: Vec<Ch> = work.caps(nthreads).iter().map(|c| Ch::new(c, ntl)).collect();
    // size the lists for every view first (as the page does: grow and bin again)
    for (vi, &(ax, ay)) in views.iter().enumerate() {
        let cam = mkcam(ax, ay, 1_000_000 + vi as u32, extra);
        for (i, c) in chs.iter_mut().enumerate() { c.bin(work, nthreads, i, &cam); }
    }
    let mut col = vec![0u32; npx];
    let mut dep: Vec<f32> = vec![];
    let mut id: Vec<i32> = vec![];
    let mut out = vec![0u32; npx];
    let bar = Barrier::new(nthreads);
    let next = AtomicUsize::new(0);
    let cam_cell = Mutex::new(mkcam(0.0, 0.0, 1, extra));
    let stop = std::sync::atomic::AtomicBool::new(false);
    let binned = Mutex::new(Instant::now());
    let pch = P(chs.as_mut_ptr());
    let (pcol, pdep, pid) = (P(col.as_mut_ptr()), P(dep.as_mut_ptr()), P(id.as_mut_ptr()));
    // one frame's work of thread i: bin its chunk, barrier, draw tiles, barrier
    let frame_of = |i: usize, cam: &Cam| {
        // SAFETY: chunk i is touched by thread i alone in phase 1; phase 2 reads every chunk, tiles are disjoint
        unsafe {
            let c = &mut *pch.get().add(i);
            work.bin(nthreads, i, cam, c);
            assert!(c.need as usize <= c.list.len() && c.sneed as usize <= c.slist.len(), "list too small");
        }
        bar.wait();
        if i == 0 { *binned.lock().unwrap() = Instant::now(); }
        unsafe {
            let ch = all_bins(pch, nthreads);
            let mut fr = Frame { color: std::slice::from_raw_parts_mut(pcol.get(), npx), depth: std::slice::from_raw_parts_mut(pdep.get(), 0), id: std::slice::from_raw_parts_mut(pid.get(), 0) };
            loop {
                let t = next.fetch_add(1, Ordering::Relaxed);
                if t >= ntl { break; }
                draw_tile(cam, &ch, &mut fr, t);
            }
        }
    };
    let worker = |i: usize| {
        loop {
            bar.wait();
            if stop.load(Ordering::Relaxed) { return; }
            let cam = *cam_cell.lock().unwrap();
            frame_of(i, &cam);
            bar.wait();
        }
    };
    let mut sum = [0.0f64; 4];
    let mut hash = 0u64;
    std::thread::scope(|sc| {
        for i in 1..nthreads { let wk = &worker; sc.spawn(move || wk(i)); }
        let mut frame = 0;
        for &(ax, ay) in views {
            let mut best = [f64::MAX; 4];
            for _ in 0..15 {
                frame += 1;
                *cam_cell.lock().unwrap() = mkcam(ax, ay, frame, extra);
                next.store(0, Ordering::Relaxed);
                let t0 = Instant::now();
                bar.wait();
                // thread 0 works as a worker for one frame; the time of its bin phase ends at the barrier inside `frame_of`
                let cam = *cam_cell.lock().unwrap();
                frame_of(0, &cam);
                bar.wait();
                let t2 = Instant::now();
                unsafe { std::ptr::copy_nonoverlapping(pcol.get(), out.as_mut_ptr(), npx); }
                let t3 = Instant::now();
                let t1 = *binned.lock().unwrap();
                best[0] = best[0].min((t1 - t0).as_secs_f64());
                best[1] = best[1].min((t2 - t1).as_secs_f64());
                best[2] = best[2].min((t3 - t2).as_secs_f64());
                best[3] = best[3].min((t3 - t0).as_secs_f64());
            }
            for k in 0..4 { sum[k] += best[k] / views.len() as f64; }
            hash = out.iter().fold(hash, |h, &x| h.wrapping_mul(0x100000001b3).wrapping_add(x as u64));
        }
        stop.store(true, Ordering::Relaxed);
        bar.wait();
    });
    println!("{nthreads} threads, ms per frame (best of 15, mean of 6 views): bin {:.2}, draw {:.2}, copy {:.2}, total {:.2}; image hash {hash:016x}", sum[0] * 1e3, sum[1] * 1e3, sum[2] * 1e3, sum[3] * 1e3);
}
