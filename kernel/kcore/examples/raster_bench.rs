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

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let b = std::fs::read(&a[1]).expect("mesh file");
    let (w, h): (u32, u32) = (a.get(2).map_or(800, |s| s.parse().unwrap()), a.get(3).map_or(600, |s| s.parse().unwrap()));
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let (nv, nt) = (u(0) as usize, u(4) as usize);
    let p: Vec<f64> = (0..3 * nv).map(|i| f32::from_le_bytes(b[8 + 4 * i..12 + 4 * i].try_into().unwrap()) as f64).collect();
    let t0: Vec<u32> = (0..3 * nt).map(|i| u(8 + 12 * nv + 4 * i)).collect();
    let face: Vec<u32> = (0..nt).map(|i| u(8 + 12 * nv + 12 * nt + 4 * i)).collect();
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for i in 0..nv { for k in 0..3 { lo[k] = lo[k].min(p[3 * i + k]); hi[k] = hi[k].max(p[3 * i + k]); } }
    let s = 2.0 / ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    let v: Vec<f64> = (0..3 * nv).map(|i| (p[i] - (lo[i % 3] + hi[i % 3]) / 2.0) * s).collect();
    let (mut keys, mut perm) = (vec![0u128; nt], vec![0u32; nt]);
    if std::env::var("NOORDER").is_ok() { for k in 0..nt { perm[k] = k as u32; } } else { order(&v, &t0, &face, &mut keys, &mut perm); }
    let mut t: Vec<u32> = (0..3 * nt).map(|i| t0[3 * perm[i / 3] as usize + i % 3]).collect();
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
    let c = vec![0.7f32; 3 * nt];
    // corner normals (the file's NRML section, triangles in file order: renumbered with the draw order) and edges
    let mut off = 8 + 16 * nt + 12 * nv;
    let (mut nc, mut ep, mut ee): (Vec<i16>, Vec<f32>, Vec<u32>) = (vec![], vec![], vec![]);
    if off + 4 <= b.len() && &b[off..off + 4] == b"LODS" {
        let nl = u(off + 8) as usize;
        off += 12;
        for _ in 0..nl { off += 4 + 8 + u(off + 4) as usize * 12 + u(off + 8) as usize * 16; }
    }
    let mut nrm_at = None;
    while off + 8 <= b.len() {
        let (tag, len) = (&b[off..off + 4], u(off + 4) as usize);
        if tag == b"NRML" { nrm_at = Some(off + 8); }
        if tag == b"EDGE" {
            let (np, ne) = (u(off + 8) as usize, u(off + 12) as usize);
            ep = (0..3 * np).map(|i| f32::from_le_bytes(b[off + 16 + 4 * i..off + 20 + 4 * i].try_into().unwrap())).collect();
            for k in 0..3 * np { ep[k] = ((ep[k] as f64 - (lo[k % 3] + hi[k % 3]) / 2.0) * s) as f32; }
            let q = off + 16 + 12 * np;
            for e in 0..ne { ee.extend([u(q + 24 * e), u(q + 24 * e + 4), u(q + 24 * e + 8), 0x00d2_d2ff]); }
        }
        off += 8 + len;
    }
    if let Some(at) = nrm_at {
        let raw: Vec<i16> = (0..9 * nt).map(|i| i16::from_le_bytes(b[at + 2 * i..at + 2 * i + 2].try_into().unwrap())).collect();
        nc = (0..9 * nt).map(|i| raw[9 * perm[i / 9] as usize + i % 9]).collect();
    }
    let m = Mesh { v: &v, t: &t, n: &n, c: &c, nc: &nc };
    let es = Edges { p: &ep, e: &ee };
    let mut vc = vec![Vtx::default(); nv];
    let mut cls = vec![Cluster::default(); nt.div_ceil(CL)];
    clusters(&m, &[], &mut cls);
    let (ntx, nty) = ((w as usize).div_ceil(TW), (h as usize).div_ceil(TH));
    let ntl = ntx * nty;
    let nseg: usize = (0..ee.len() / 4).map(|e| ee[4 * e + 1] as usize).sum::<usize>() + 64;
    let mut rec = vec![Rec::default(); RECS_PER_TRI * nt];
    let (mut start, mut list, mut need) = (vec![0u32; ntl + 1], vec![0u32; 40 * nt + 1024], 0u32);
    let (mut seg, mut sstart, mut slist, mut sneed) = (vec![Seg::default(); nseg], vec![0u32; ntl + 1], vec![0u32; 8 * nseg], 0u32);
    let npx = (w * h) as usize;
    let (mut col, mut dep, mut id) = (vec![0u32; npx], vec![0f32; 0], vec![0i32; 0]);
    let mut tt = [0.0f64; 5];
    let mut frame = 0;
    let mut pairs = 0u32;
    if std::env::var("PROF").is_ok() { prof::start(); }
    for &(ax, ay) in &[(0.0f64, 0.0f64), (0.6, -0.5), (-0.6, 0.5), (1.2, 0.8), (0.3, 1.7), (-0.9, -1.1)] {
        let mut best = [f64::MAX; 5];
        for _ in 0..9 {
            frame += 1;
            let (cx, sx, cy, sy) = (ax.cos(), ax.sin(), ay.cos(), ay.sin());
            let mut cam = Cam { r: [cy, 0.0, sy, sx * sy, cx, -sx * cy, -cx * sy, sx, cx * cy], t: [0.0, 0.0, -2.5], f: (h as f64 / 2.0) / 0.4f64.tan(), w, h, flags: 1 | 2, frame, ntx: ntx as u32, nty: nty as u32, look: Look::default() };
            cam.look.bias = 0.004;
            let t0 = Instant::now();
            let mut bi = Bins { rec: &mut rec, start: &mut start, list: &mut list, need: &mut need, seg: &mut seg, sstart: &mut sstart, slist: &mut slist, sneed: &mut sneed };
            bin(&m, &cls, &cam, &mut vc, &mut bi, 0, nt);
            assert!(*bi.need as usize <= bi.list.len(), "list too small: {}", *bi.need);
            let t1 = Instant::now();
            bin_edges(&es, &cam, &mut bi, 0, ee.len() / 4);
            let t2 = Instant::now();
            pairs = *bi.need;
            let ch = [bi];
            let mut fr = Frame { color: &mut col, depth: &mut dep, id: &mut id };
            // all, without edges, triangles only (the rest is the background fill)
            let mut run = |flags: u32| { let c = Cam { flags: cam.flags | flags, ..cam }; let t = Instant::now(); for tile in 0..ntl { draw_tile(&c, &ch, &mut fr, tile); } t.elapsed().as_secs_f64() };
            let (all, noedge, tris) = (run(0), run(NO_EDGES), run(NO_EDGES | NO_SHADE));
            best[0] = best[0].min((t1 - t0).as_secs_f64());
            best[1] = best[1].min((t2 - t1).as_secs_f64());
            best[2] = best[2].min(tris);
            best[3] = best[3].min((noedge - tris).max(0.0));
            best[4] = best[4].min((all - noedge).max(0.0));
        }
        for k in 0..5 { tt[k] += best[k] / 6.0; }
    }
    if let Ok(p) = std::env::var("PROF") { prof::dump(&p); }
    println!("{nt} tris, {} edge segments, {w}x{h}, one thread, ms per frame (best of 9, mean of 6 views): bin tris {:.2}, bin edges {:.2}, tris {:.2}, shade {:.2}, edges {:.2}; {pairs} triangle-tile pairs (last view)", nseg - 64, tt[0] * 1e3, tt[1] * 1e3, tt[2] * 1e3, tt[3] * 1e3, tt[4] * 1e3);
}
