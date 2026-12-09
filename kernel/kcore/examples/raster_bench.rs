//! native timing of kcore::raster on a `brep mesh --out` file: raster_bench FILE.mesh [W H]
//! Reports, per phase (bin triangles, bin edges, triangles, shading, edges), the mean over 6 views of the fastest of 9
//! repetitions (robust to a busy machine), on one thread.
use kcore::raster::*;
use std::time::Instant;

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

struct Scene { nv: usize, nt: usize, v: Vec<f64>, t: Vec<u32>, n: Vec<f64>, c: Vec<f32>, nc: Vec<i16>, perm: Vec<u32> }

/// CPU time of this thread in seconds (immune to the other processes sharing the cores, unlike wall time)
fn cpu() -> f64 {
    #[repr(C)] struct Ts { s: i64, ns: i64 }
    unsafe extern "C" { fn clock_gettime(id: i32, ts: *mut Ts) -> i32; }
    let mut t = Ts { s: 0, ns: 0 };
    unsafe { clock_gettime(3, &mut t); }
    t.s as f64 + t.ns as f64 * 1e-9
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let b = std::fs::read(&a[1]).expect("mesh file");
    let (w, h): (u32, u32) = (a.get(2).map_or(800, |s| s.parse().unwrap()), a.get(3).map_or(600, |s| s.parse().unwrap()));
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let (mut blocks, mut off, _, _) = read_blocks(&b);
    // the detail level the page picks: the coarsest whose error projected at the nearest point of the model stays within
    // `px` pixels (model scaled to diagonal 2 at distance 2.5, so the nearest point is about 1.5 away); LEVEL=k forces one
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for i in 0..blocks[0].v.len() / 3 { for k in 0..3 { lo[k] = lo[k].min(blocks[0].v[3 * i + k]); hi[k] = hi[k].max(blocks[0].v[3 * i + k]); } }
    let s = 2.0 / ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    let f_px = (h as f64 / 2.0) / 0.4f64.tan();
    let level = match std::env::var("LEVEL") {
        Ok(l) => l.parse::<usize>().unwrap().min(blocks.len() - 1),
        Err(_) => (1..blocks.len()).filter(|&i| blocks[i].err * s * f_px / 1.5 <= 1.0).last().unwrap_or(0),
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
    let sc = {
        let bl = &blocks[level];
        let (nv, nt) = (bl.v.len() / 3, bl.t.len() / 3);
        let v: Vec<f64> = (0..3 * nv).map(|i| (bl.v[i] - (lo[i % 3] + hi[i % 3]) / 2.0) * s).collect();
        let (mut keys, mut perm) = (vec![0u128; nt], vec![0u32; nt]);
        if std::env::var("NOORDER").is_ok() { for k in 0..nt { perm[k] = k as u32; } } else { order(&v, &bl.t, &bl.face, &mut keys, &mut perm); }
        let mut t: Vec<u32> = (0..3 * nt).map(|i| bl.t[3 * perm[i / 3] as usize + i % 3]).collect();
        let (mut vnew, mut vold) = (vec![0u32; nv], vec![0u32; nv]);
        renumber(&mut t, &mut vnew, &mut vold);
        let v: Vec<f64> = (0..3 * nv).map(|i| v[3 * vold[i / 3] as usize + i % 3]).collect();
        let mut n = vec![0.0; 3 * nt];
        for k in 0..nt {
            let (a, b, c) = (3 * t[3 * k] as usize, 3 * t[3 * k + 1] as usize, 3 * t[3 * k + 2] as usize);
            let (u, q) = ([v[b] - v[a], v[b + 1] - v[a + 1], v[b + 2] - v[a + 2]], [v[c] - v[a], v[c + 1] - v[a + 1], v[c + 2] - v[a + 2]]);
            let x = [u[1] * q[2] - u[2] * q[1], u[2] * q[0] - u[0] * q[2], u[0] * q[1] - u[1] * q[0]];
            let l = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
            if l > 0.0 { n[3 * k..3 * k + 3].copy_from_slice(&[x[0] / l, x[1] / l, x[2] / l]); }
        }
        let nc: Vec<i16> = if nrm_at.is_some() {
            let q = bl.nrm_at;
            let raw: Vec<i16> = (0..9 * nt).map(|i| i16::from_le_bytes(b[q + 2 * i..q + 2 * i + 2].try_into().unwrap())).collect();
            (0..9 * nt).map(|i| raw[9 * perm[i / 9] as usize + i % 9]).collect()
        } else { vec![] };
        Scene { nv, nt, v, t, n, c: vec![0.7f32; 3 * nt], nc, perm }
    };
    let _ = sc.perm.len();
    let (nv, nt) = (sc.nv, sc.nt);
    let es = Edges { p: &ep, e: &ee };
    let m = Mesh { v: &sc.v, t: &sc.t, n: &sc.n, c: &sc.c, nc: &sc.nc };
    let nthreads: usize = std::env::var("THREADS").ok().and_then(|x| x.parse().ok()).unwrap_or(4);
    let (ntx, nty) = ((w as usize).div_ceil(TW), (h as usize).div_ceil(TH));
    let ntl = ntx * nty;
    let mut cls = vec![Cluster::default(); nt.div_ceil(CL)];
    clusters(&m, &[], &mut cls);
    let views = [(0.0f64, 0.0f64), (0.6, -0.5), (-0.6, 0.5), (1.2, 0.8), (0.3, 1.7), (-0.9, -1.1)];
    let mkcam = |ax: f64, ay: f64, frame: u32, flags: u32| {
        let (cx, sx, cy, sy) = (ax.cos(), ax.sin(), ay.cos(), ay.sin());
        let mut cam = Cam { r: [cy, 0.0, sy, sx * sy, cx, -sx * cy, -cx * sy, sx, cx * cy], t: [0.0, 0.0, -2.5], f: f_px, w, h, flags: 1 | 2 | flags, frame, ntx: ntx as u32, nty: nty as u32, look: Look::default() };
        cam.look.bias = 0.004;
        cam
    };
    let npx = (w * h) as usize;
    let nseg: usize = (0..ee.len() / EW).map(|e| ee[EW * e + 1] as usize).sum::<usize>() + 64;
    let mode = std::env::var("MODE").unwrap_or_else(|_| "both".into());
    println!("{} tris (level {level} of {}), {} edge segments, {w}x{h}", nt, blocks.len() - 1, nseg - 64);
    if mode != "mt" {
        // one thread, per phase
        let mut vc = vec![Vtx::default(); nv];
        let mut rec = vec![Rec::default(); RECS_PER_TRI * nt];
        let (mut start, mut list, mut need) = (vec![0u32; ntl + 1], vec![0u32; 40 * nt + 1024], 0u32);
        let (mut seg, mut sstart, mut slist, mut sneed) = (vec![Seg::default(); nseg], vec![0u32; ntl + 1], vec![0u32; 8 * nseg], 0u32);
        let (mut col, mut dep, mut id) = (vec![0u32; npx], vec![0f32; 0], vec![0i32; 0]);
        let mut tt = [0.0f64; 5];
        let mut frame = 0;
        let mut pairs = 0u32;
        if std::env::var("PROF").is_ok() { prof::start(); }
        for &(ax, ay) in &views {
            let mut best = [f64::MAX; 5];
            for _ in 0..9 {
                frame += 1;
                let cam = mkcam(ax, ay, frame, 0);
                let t0 = cpu();
                let mut bi = Bins { rec: &mut rec, start: &mut start, list: &mut list, need: &mut need, seg: &mut seg, sstart: &mut sstart, slist: &mut slist, sneed: &mut sneed };
                bin(&m, &cls, &cam, &mut vc, &mut bi, 0, nt);
                if *bi.need as usize > bi.list.len() { let n = *bi.need as usize * 5 / 4; drop(bi); list = vec![0u32; n]; bi = Bins { rec: &mut rec, start: &mut start, list: &mut list, need: &mut need, seg: &mut seg, sstart: &mut sstart, slist: &mut slist, sneed: &mut sneed }; bin(&m, &cls, &cam, &mut vc, &mut bi, 0, nt); }
                assert!(*bi.need as usize <= bi.list.len(), "list too small: {}", *bi.need);
                let t1 = cpu();
                bin_edges(&es, &cam, &mut bi, 0, ee.len() / EW);
                let t2 = cpu();
                pairs = *bi.need;
                let ch = [bi];
                let mut fr = Frame { color: &mut col, depth: &mut dep, id: &mut id };
                // all, without edges, triangles only (the rest is the background fill)
                let mut run = |flags: u32| { let c = Cam { flags: cam.flags | flags, ..cam }; let t = cpu(); for tile in 0..ntl { draw_tile(&c, &ch, &mut fr, tile); } cpu() - t };
                let (all, noedge, tris) = (run(0), run(NO_EDGES), run(NO_EDGES | NO_SHADE));
                best[0] = best[0].min(t1 - t0);
                best[1] = best[1].min(t2 - t1);
                best[2] = best[2].min(tris);
                best[3] = best[3].min((noedge - tris).max(0.0));
                best[4] = best[4].min((all - noedge).max(0.0));
            }
            for k in 0..5 { tt[k] += best[k] / views.len() as f64; }
        }
        if let Ok(p) = std::env::var("PROF") { prof::dump(&p); }
        if let Ok(p) = std::env::var("DUMP") {
            let cam = mkcam(0.6, -0.5, 77, 0);
            let mut bi = Bins { rec: &mut rec, start: &mut start, list: &mut list, need: &mut need, seg: &mut seg, sstart: &mut sstart, slist: &mut slist, sneed: &mut sneed };
            bin(&m, &cls, &cam, &mut vc, &mut bi, 0, nt);
            bin_edges(&es, &cam, &mut bi, 0, ee.len() / EW);
            let ch = [bi];
            let mut fr = Frame { color: &mut col, depth: &mut dep, id: &mut id };
            for tile in 0..ntl { draw_tile(&cam, &ch, &mut fr, tile); }
            // DUMP=file writes the frame; with the file present, it is compared instead: the number of pixels that differ
            match std::fs::read(&p) {
                Ok(old) => println!("frame differs from {p} in {} pixels", col.iter().zip(old.chunks(4)).filter(|(x, o)| x.to_le_bytes() != **o).count()),
                Err(_) => std::fs::write(p, col.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()).unwrap(),
            }
        }
        if std::env::var("VIS").is_ok() {
            let cam = mkcam(0.6, -0.5, 99, KEEP_DEPTH);
            let mut idb = vec![0i32; npx];
            let mut depb = vec![0f32; npx];
            let mut bi = Bins { rec: &mut rec, start: &mut start, list: &mut list, need: &mut need, seg: &mut seg, sstart: &mut sstart, slist: &mut slist, sneed: &mut sneed };
            bin(&m, &cls, &cam, &mut vc, &mut bi, 0, nt);
            let nrec = bi.rec.iter().filter(|r| r.area > 0.0).count();
            let ch = [bi];
            let mut fr = Frame { color: &mut col, depth: &mut depb, id: &mut idb };
            for tile in 0..ntl { draw_tile(&cam, &ch, &mut fr, tile); }
            let mut seen = std::collections::HashSet::new();
            let mut pairs_vis = 0usize;
            for tile in 0..ntl { let (tx, ty) = (tile % ntx, tile / ntx); let mut s = std::collections::HashSet::new(); for y in ty * TH..((ty + 1) * TH).min(h as usize) { for x in tx * TW..((tx + 1) * TW).min(w as usize) { let i = idb[y * w as usize + x]; if i >= 0 { s.insert(i); seen.insert(i); } } } pairs_vis += s.len(); }
            println!("records {nrec}, visible triangles {}, triangle-tile pairs {}, visible pairs {pairs_vis}", seen.len(), *ch[0].need);
        }
        println!("one thread CPU time, ms per frame (best of 9, mean of 6 views): bin tris {:.2}, bin edges {:.2}, tris {:.2}, shade {:.2}, edges {:.2}; {pairs} triangle-tile pairs (last view)", tt[0] * 1e3, tt[1] * 1e3, tt[2] * 1e3, tt[3] * 1e3, tt[4] * 1e3);
    }
    if mode != "st" { mt(&m, &cls, &es, &mkcam, &views, nthreads, nt, nv, ntl, nseg, ee.len() / EW, npx); }
}

/// raw pointer that may cross threads (each thread writes its own chunk or tiles; the barriers order the phases)
struct P<T>(*mut T);
impl<T> Clone for P<T> { fn clone(&self) -> Self { *self } }
impl<T> Copy for P<T> {}
impl<T> P<T> { fn get(self) -> *mut T { self.0 } }
unsafe impl<T> Send for P<T> {}
unsafe impl<T> Sync for P<T> {}

struct Ch { rec: Vec<Rec>, start: Vec<u32>, list: Vec<u32>, need: u32, seg: Vec<Seg>, sstart: Vec<u32>, slist: Vec<u32>, sneed: u32, vc: Vec<Vtx> }

/// the bins of every chunk (aliasing views: phase 2 only reads them)
unsafe fn all_bins<'a>(p: P<Ch>, n: usize) -> Vec<Bins<'a>> {
    use std::slice::from_raw_parts_mut as sm;
    (0..n).map(|k| unsafe { let c = &mut *p.get().add(k); Bins { rec: sm(c.rec.as_mut_ptr(), c.rec.len()), start: sm(c.start.as_mut_ptr(), c.start.len()), list: sm(c.list.as_mut_ptr(), c.list.len()), need: &mut *(&mut c.need as *mut u32), seg: sm(c.seg.as_mut_ptr(), c.seg.len()), sstart: sm(c.sstart.as_mut_ptr(), c.sstart.len()), slist: sm(c.slist.as_mut_ptr(), c.slist.len()), sneed: &mut *(&mut c.sneed as *mut u32) } }).collect()
}

/// the page's pipeline on `nthreads` threads: each bins its triangle range (and an edge range), barrier, tiles taken
/// from a shared counter, barrier; then the copy-out (a memcpy of the frame, as the page does into its ImageData)
#[allow(clippy::too_many_arguments)]
fn mt(m: &Mesh, cls: &[Cluster], es: &Edges, mkcam: &dyn Fn(f64, f64, u32, u32) -> Cam, views: &[(f64, f64)], nthreads: usize, nt: usize, nv: usize, ntl: usize, nseg: usize, ne: usize, npx: usize) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Barrier, Mutex};
    let ncl = nt.div_ceil(CL);
    let ranges: Vec<(usize, usize)> = (0..nthreads).map(|i| ((CL * (ncl * i / nthreads)).min(nt), (CL * (ncl * (i + 1) / nthreads)).min(nt))).collect();
    let eranges: Vec<(usize, usize)> = (0..nthreads).map(|i| (ne * i / nthreads, ne * (i + 1) / nthreads)).collect();
     let mut chs: Vec<Ch> = ranges.iter().map(|&(a, b)| Ch { rec: vec![Rec::default(); RECS_PER_TRI * (b - a) + 1], start: vec![0; ntl + 1], list: vec![0; 40 * (b - a) + 1024], need: 0, seg: vec![Seg::default(); nseg], sstart: vec![0; ntl + 1], slist: vec![0; 8 * nseg], sneed: 0, vc: vec![Vtx::default(); nv] }).collect();
    // size the lists for every view first (as the page does: grow and bin again)
    for (vi, &(ax, ay)) in views.iter().enumerate() {
        let cam = mkcam(ax, ay, 1_000_000 + vi as u32, 0);
        for (i, c) in chs.iter_mut().enumerate() {
            loop {
                let mut bi = Bins { rec: &mut c.rec, start: &mut c.start, list: &mut c.list, need: &mut c.need, seg: &mut c.seg, sstart: &mut c.sstart, slist: &mut c.slist, sneed: &mut c.sneed };
                bin(m, cls, &cam, &mut c.vc, &mut bi, ranges[i].0, ranges[i].1);
                if *bi.need as usize <= bi.list.len() { break; }
                let n = *bi.need as usize * 5 / 4;
                c.list = vec![0; n];
            }
            let mut bi = Bins { rec: &mut c.rec, start: &mut c.start, list: &mut c.list, need: &mut c.need, seg: &mut c.seg, sstart: &mut c.sstart, slist: &mut c.slist, sneed: &mut c.sneed };
            bin_edges(es, &cam, &mut bi, eranges[i].0, eranges[i].1);
            assert!(*bi.sneed as usize <= bi.slist.len(), "segment list too small");
        }
    }
    let mut col = vec![0u32; npx];
    let mut dep: Vec<f32> = vec![];
    let mut id: Vec<i32> = vec![];
    let mut out = vec![0u32; npx];
    let bar = Barrier::new(nthreads);
    let next = AtomicUsize::new(0);
    let cam_cell = Mutex::new(mkcam(0.0, 0.0, 1, 0));
    let stop = std::sync::atomic::AtomicBool::new(false);
    let pch = P(chs.as_mut_ptr());
    let pcol = P(col.as_mut_ptr());
    let (pdep, pid) = (P(dep.as_mut_ptr()), P(id.as_mut_ptr()));
    let worker = |i: usize| {
        loop {
            bar.wait();
            if stop.load(Ordering::Relaxed) { return; }
            let cam = *cam_cell.lock().unwrap();
            // SAFETY: chunk i is touched by thread i alone in phase 1; phase 2 reads every chunk, tiles are disjoint
            unsafe {
                let c = &mut *pch.get().add(i);
                let mut bi = Bins { rec: &mut c.rec, start: &mut c.start, list: &mut c.list, need: &mut c.need, seg: &mut c.seg, sstart: &mut c.sstart, slist: &mut c.slist, sneed: &mut c.sneed };
                bin(m, cls, &cam, &mut c.vc, &mut bi, ranges[i].0, ranges[i].1);
                assert!(*bi.need as usize <= bi.list.len(), "list too small: {}", *bi.need);
                bin_edges(es, &cam, &mut bi, eranges[i].0, eranges[i].1);
            }
            bar.wait();
            unsafe {
                let ch = all_bins(pch, nthreads);
                let mut fr = Frame { color: std::slice::from_raw_parts_mut(pcol.get(), npx), depth: std::slice::from_raw_parts_mut(pdep.get(), 0), id: std::slice::from_raw_parts_mut(pid.get(), 0) };
                loop {
                    let t = next.fetch_add(1, Ordering::Relaxed);
                    if t >= ntl { break; }
                    draw_tile(&cam, &ch, &mut fr, t);
                }
            }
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
                *cam_cell.lock().unwrap() = mkcam(ax, ay, frame, 0);
                next.store(0, Ordering::Relaxed);
                let t0 = Instant::now();
                bar.wait();
                // thread 0 works as a worker for one frame
                {
                    let cam = *cam_cell.lock().unwrap();
                    unsafe {
                        let c = &mut *pch.get();
                        let mut bi = Bins { rec: &mut c.rec, start: &mut c.start, list: &mut c.list, need: &mut c.need, seg: &mut c.seg, sstart: &mut c.sstart, slist: &mut c.slist, sneed: &mut c.sneed };
                        bin(m, cls, &cam, &mut c.vc, &mut bi, ranges[0].0, ranges[0].1);
                        assert!(*bi.need as usize <= bi.list.len(), "list too small: {}", *bi.need);
                        bin_edges(es, &cam, &mut bi, eranges[0].0, eranges[0].1);
                    }
                }
                bar.wait();
                let t1 = Instant::now();
                unsafe {
                    let cam = *cam_cell.lock().unwrap();
                    let ch = all_bins(pch, nthreads);
                    let mut fr = Frame { color: std::slice::from_raw_parts_mut(pcol.get(), npx), depth: std::slice::from_raw_parts_mut(pdep.get(), 0), id: std::slice::from_raw_parts_mut(pid.get(), 0) };
                    loop {
                        let t = next.fetch_add(1, Ordering::Relaxed);
                        if t >= ntl { break; }
                        draw_tile(&cam, &ch, &mut fr, t);
                    }
                }
                bar.wait();
                let t2 = Instant::now();
                unsafe { std::ptr::copy_nonoverlapping(pcol.get(), out.as_mut_ptr(), npx); }
                let t3 = Instant::now();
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
