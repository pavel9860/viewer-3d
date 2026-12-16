//! native timing of kcore::raster on a `brep mesh --out` file (baked, or instanced with `--instanced`): raster_bench FILE.kin2 [W H]
//! Reports (HASHES=file: frame hashes of 6 views, compared when the file exists; FLAT=1: flat shading; FULL=N with PROF=file: one pass with stage switches N per repetition; REPS=n repetitions), per phase (bin triangles, bin edges, tile setup with background fill, triangles, shading, edges), the mean over 6 views of the fastest of 9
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
        #[allow(clippy::needless_range_loop)] for i in 0..n { out += &format!("{:x}\n", unsafe { PC[i] }.wrapping_sub(base)); }
        std::fs::write(path, out).unwrap();
    }
}

/// the file's blocks: vertex/triangle/face columns of the mesh (level 0) and of each detail level, with each level's error and
/// corner normals (empty without)
struct Block { v: Vec<f64>, t: Vec<u32>, face: Vec<u32>, err: f64, nc: Vec<i16> }

/// part `p` of a KINS v2 file at every level (decoded), and the whole decoded file
fn read_blocks(d: &meshio::kins2::DecodedFile, p: usize) -> Vec<Block> {
    d.chunks[p].iter().map(|c| Block {
        v: c.pos.iter().map(|&x| x as f64).collect(), t: c.tri.clone(), face: c.face.clone(), err: c.err as f64, nc: c.nrm.clone().unwrap_or_default(),
    }).collect()
}

/// CPU time of this thread in seconds (immune to the other processes sharing the cores, unlike wall time)
fn cpu() -> f64 {
    #[repr(C)] struct Ts { s: i64, ns: i64 }
    unsafe extern "C" { fn clock_gettime(id: i32, ts: *mut Ts) -> i32; }
    let mut t = Ts { s: 0, ns: 0 };
    unsafe { clock_gettime(3, &mut t); }
    t.s as f64 + t.ns as f64 * 1e-9
}

/// what one thread starts with for its chunk: capacities of its records, segments and vertex cache (the records and
/// segments grow when a frame needs more: `Ch::bin`)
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
    /// bin chunk `i` of `k` with `w`, growing the records, segments and lists until they hold the frame (as the page does);
    /// returns the CPU seconds of the last attempt for the triangles and for the edges (the scene bins both at once: all in
    /// the first)
    fn bin(&mut self, w: &dyn Work, k: usize, i: usize, cam: &Cam) -> (f64, f64) {
        loop {
            let t = w.bin(k, i, cam, self);
            if self.need & OVER != 0 { self.rec = vec![Rec::default(); grown(self.need & !OVER)]; }
            if self.sneed & OVER != 0 { self.seg = vec![Seg::default(); grown(self.sneed & !OVER)]; }
            if (self.need | self.sneed) & OVER != 0 { continue; }
            if self.need as usize <= self.list.len() && self.sneed as usize <= self.slist.len() { return t; }
            if self.need as usize > self.list.len() { self.list = vec![0; grown(self.need)]; }
            if self.sneed as usize > self.slist.len() { self.slist = vec![0; grown(self.sneed)]; }
        }
    }
}

/// the capacity a buffer grows to when a frame needs `n` entries
fn grown(n: u32) -> usize { n as usize * 5 / 4 + 64 }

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
    fn caps(&self, k: usize) -> Vec<Caps> {
        let (tr, er) = self.ranges(k);
        tr.iter().zip(&er).map(|(&(a, b), &(e0, e1))| {
            let segs: usize = (e0..e1).map(|e| self.es.e[EW * e + 1] as usize).sum();
            Caps { rec: b - a, seg: segs / 4 + 64, vc: self.nv }
        }).collect()
    }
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
    let b = std::fs::read(&a[1]).expect("display file (KINS v2)");
    let dec = meshio::kins2::read(&b).expect("not a KINS v2 file");
    let (w, h): (u32, u32) = (a.get(2).map_or(800, |s| s.parse().unwrap()), a.get(3).map_or(600, |s| s.parse().unwrap()));
    let f_px = (h as f64 / 2.0) / 0.4f64.tan();
    let nthreads: usize = std::env::var("THREADS").ok().and_then(|x| x.parse().ok()).unwrap_or(4);
    let (ntx, nty) = ((w as usize).div_ceil(TW), (h as usize).div_ceil(TH));
    let ntl = ntx * nty;
    // DIST: the camera distance (the model has diagonal 2 about the origin; 2.5 sees all of it)
    let dist: f64 = std::env::var("DIST").ok().and_then(|x| x.parse().ok()).unwrap_or(2.5);
    let mkcam = |ax: f64, ay: f64, frame: u32, flags: u32| {
        let (cx, sx, cy, sy) = (ax.cos(), ax.sin(), ay.cos(), ay.sin());
        let mut cam = Cam { r: [cy, 0.0, sy, sx * sy, cx, -sx * cy, -cx * sy, sx, cx * cy], t: [0.0, 0.0, -dist], f: f_px, w, h, flags: 1 | if std::env::var("EDGES").is_ok_and(|e| e == "0") { 0 } else { 2 } | flags, frame, ntx: ntx as u32, nty: nty as u32, look: Look::default() };
        cam.look.bias = 0.004;
        cam
    };
    let level_env = std::env::var("LEVEL").ok().map(|l| l.parse::<usize>().unwrap());
    // the scene: a KINS file as instances (EXPAND=1: placed into one mesh first, the same scene through the baked path), or a
    // baked mesh file
    let (mut flat, kins): (Option<Flat>, Option<kins::Kins>) = if !kins::is_flat(&dec) {
        let k = kins::load(&dec, f_px, level_env);
        if std::env::var("EXPAND").is_ok() { (Some(k.expand()), None) } else { (None, Some(k)) }
    } else { (None, None) };
    if flat.is_none() && kins.is_none() { flat = Some(load_baked(&dec, f_px, level_env)); }
    let mode = std::env::var("MODE").unwrap_or_else(|_| "both".into());
    let views = [(0.0f64, 0.0f64), (0.6, -0.5), (-0.6, 0.5), (1.2, 0.8), (0.3, 1.7), (-0.9, -1.1)];
    // the baked pieces borrow from `flat`
    let (m, cls, es);
    let (baked, scene);
    let work: &dyn Work = if let Some(fl) = &flat {
        m = Mesh { v32: &[], org: [0.0; 3], sc: 1.0, v: &fl.v, t: &fl.t, n: &fl.n, c: &fl.c, nc: &fl.nc };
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
        let mut tt = [0.0f64; 6];
        let mut frame = 0;
        let (mut pairs, mut spairs) = (0u32, 0u32);
        if std::env::var("PROF").is_ok() { prof::start(); }
        for &(ax, ay) in &views {
            let mut best = [f64::MAX; 6];
            for _ in 0..std::env::var("REPS").ok().and_then(|x| x.parse().ok()).unwrap_or(9) {
                frame += 1;
                let cam = mkcam(ax, ay, frame, kins_flags(&kins));
                let (tb, eb) = ch.bin(work, 1, 0, &cam);
                pairs = ch.need;
                spairs = ch.sneed;
                let bi = ch.bins();
                let chs = [bi];
                let mut fr = Frame { color: &mut col, depth: &mut dep, id: &mut id, clean: &mut [] };
                // all, without edges, triangles only, and the tile setup with the background fill alone (what is left of a frame with nothing drawn)
                let mut run = |flags: u32| { let c = Cam { flags: cam.flags | flags, ..cam }; let t = cpu(); for tile in 0..ntl { draw_tile(&c, &chs, &mut fr, tile); } cpu() - t };
                // FULL=N (for PROF): only one pass per repetition, with the stage switches N (0: the whole frame; 96: triangles only)
                if let Ok(f) = std::env::var("FULL") { run(f.parse().unwrap_or(0)); continue; }
                let (all, noedge, tris, clear) = (run(0), run(NO_EDGES), run(NO_EDGES | NO_SHADE), run(NO_EDGES | NO_SHADE | NO_TRIS));
                best[0] = best[0].min(tb);
                best[1] = best[1].min(eb);
                best[2] = best[2].min((tris - clear).max(0.0));
                best[5] = best[5].min(clear);
                best[3] = best[3].min((noedge - tris).max(0.0));
                best[4] = best[4].min((all - noedge).max(0.0));
            }
            for k in 0..6 { tt[k] += best[k] / views.len() as f64; }
            if std::env::var("PERVIEW").is_ok() { println!("view ({ax}, {ay}): bin {:.2}+{:.2} clear {:.2} tris {:.2} shade {:.2} edges {:.2} ms; {pairs} triangle-tile pairs, {spairs} segment-tile pairs", best[0] * 1e3, best[1] * 1e3, best[5] * 1e3, best[2] * 1e3, best[3] * 1e3, best[4] * 1e3); }
        }
        if let Ok(p) = std::env::var("PROF") { prof::dump(&p); }
        if let Ok(p) = std::env::var("DUMP") {
            let cam = mkcam(0.6, -0.5, 77, kins_flags(&kins));
            ch.bin(work, 1, 0, &cam);
            let chs = [ch.bins()];
            let mut fr = Frame { color: &mut col, depth: &mut dep, id: &mut id, clean: &mut [] };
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
        // HASHES=file: a hash of each of the 6 views' frames (edges on, one thread), written, or with the file present compared
        // with it: the number of views whose frame is not byte-identical
        if let Ok(p) = std::env::var("HASHES") {
            let mut lines = String::new();
            for (vi, &(ax, ay)) in views.iter().enumerate() {
                // colour, depth (1/z bits) and triangle id of the frame, one hash each
                let cam = mkcam(ax, ay, 200 + vi as u32, kins_flags(&kins) | KEEP_DEPTH);
                ch.bin(work, 1, 0, &cam);
                let chs = [ch.bins()];
                let (mut hd, mut hi) = (vec![0f32; npx], vec![0i32; npx]);
                let mut fr = Frame { color: &mut col, depth: &mut hd, id: &mut hi, clean: &mut [] };
                for tile in 0..ntl { draw_tile(&cam, &chs, &mut fr, tile); }
                let fnv = |h: u64, x: u64| (h ^ x).wrapping_mul(0x100_0000_01b3);
                let h = col.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| fnv(h, x as u64));
                let hz = hd.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| fnv(h, x.to_bits() as u64));
                let hid = hi.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| fnv(h, x as u32 as u64));
                lines += &format!("{h:016x} {hz:016x} {hid:016x}\n");
                if std::env::var("VISCOUNT").is_ok() {
                    let mut seen = std::collections::HashSet::new();
                    for &x in hi.iter() { if x >= 0 { seen.insert(x); } }
                    println!("view {vi}: {} distinct triangle ids in the frame, {} triangle-tile pairs", seen.len(), ch.need);
                }
            }
            match std::fs::read_to_string(&p) {
                Ok(old) => println!("{} of {} views differ from {p}", old.lines().zip(lines.lines()).filter(|(a, b)| a != b).count(), views.len()),
                Err(_) => std::fs::write(&p, lines).unwrap(),
            }
        }
        // CLEANCHECK=1: frames drawn into one persistent buffer with the per-tile clean flags (a tile with nothing to draw keeps its
        // background pixels) against the same frames drawn into a fresh buffer: the number of pixels that differ must be 0
        if std::env::var("CLEANCHECK").is_ok() {
            let mut keep = vec![0xdead_beefu32; npx];
            let mut clean = vec![0u8; ntl];
            let (mut diff, mut skipped, mut tiles_seen) = (0usize, 0usize, 0usize);
            for (vi, &(ax, ay)) in views.iter().chain(views.iter().rev()).chain(views.iter()).enumerate() {
                let cam = mkcam(ax, ay, 300 + vi as u32, kins_flags(&kins));
                ch.bin(work, 1, 0, &cam);
                let chs = [ch.bins()];
                let before = clean.clone();
                let mut fr = Frame { color: &mut keep, depth: &mut dep, id: &mut id, clean: &mut clean };
                for tile in 0..ntl { draw_tile(&cam, &chs, &mut fr, tile); }
                skipped += (0..ntl).filter(|&t| before[t] != 0 && clean[t] != 0).count();
                tiles_seen += ntl;
                let mut fr = Frame { color: &mut col, depth: &mut dep, id: &mut id, clean: &mut [] };
                for tile in 0..ntl { draw_tile(&cam, &chs, &mut fr, tile); }
                diff += keep.iter().zip(col.iter()).filter(|(a, b)| a != b).count();
            }
            println!("clean flags: {diff} pixels differ over 18 frames; {skipped} of {tiles_seen} tiles kept their background");
        }
        // EDGEAUDIT=1: per view, what becomes of every B-rep edge of the file (see `audit`)
        if std::env::var("EDGEAUDIT").is_ok()
            && let Some(fl) = &flat {
                for (vi, &(ax, ay)) in views.iter().enumerate() {
                    let cam = mkcam(ax, ay, 90 + vi as u32, KEEP_DEPTH);
                    ch.bin(work, 1, 0, &cam);
                    let chs = [ch.bins()];
                    let (mut c2, mut d2, mut i2) = (vec![0u32; npx], vec![0f32; npx], vec![0i32; npx]);
                    let mut fr = Frame { color: &mut c2, depth: &mut d2, id: &mut i2, clean: &mut [] };
                    for tile in 0..ntl { draw_tile(&cam, &chs, &mut fr, tile); }
                    // after shading the ids are the triangles' (`draw_tile`)
                    audit(fl, &cam, &d2, &i2, vi);
                }
            }
        println!("one thread CPU time, ms per frame (best of 9, mean of 6 views): bin tris {:.2}, bin edges {:.2}, clear {:.2}, tris {:.2}, shade {:.2}, edges {:.2}; {pairs} triangle-tile pairs, {spairs} segment-tile pairs (last view){}", tt[0] * 1e3, tt[1] * 1e3, tt[5] * 1e3, tt[2] * 1e3, tt[3] * 1e3, tt[4] * 1e3, if kins.is_some() { " (instanced scene: edges are binned with the triangles)" } else { "" });
    }
    if mode != "st" { mt(work, &mkcam, kins_flags(&kins), &views, nthreads, ntl, npx); }
}

/// `Cam::flags` of the instanced scene's frames
fn kins_flags(k: &Option<kins::Kins>) -> u32 { if k.is_some() { KEYED_EDGES } else { 0 } }

/// a baked mesh ready for the renderer (the page's preparation: draw order, renumbered vertices, normals)
pub struct Flat { pub nv: usize, pub nt: usize, pub v: Vec<f64>, pub t: Vec<u32>, pub n: Vec<f64>, pub c: Vec<f32>, pub nc: Vec<i16>, pub ep: Vec<f32>, pub ee: Vec<u32>, pub ef: Vec<[u32; 3]>, pub tf: Vec<u32>, pub level: usize, pub levels: usize }

/// the baked file's detail level (the coarsest whose error projected at the nearest point of the model stays within a pixel:
/// model scaled to diagonal 2 at distance 2.5, so the nearest point is about 1.5 away) as a `Flat`
fn load_baked(d: &meshio::kins2::DecodedFile, f_px: f64, level_env: Option<usize>) -> Flat {
    let blocks = read_blocks(d, 0);
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for i in 0..blocks[0].v.len() / 3 { for k in 0..3 { lo[k] = lo[k].min(blocks[0].v[3 * i + k]); hi[k] = hi[k].max(blocks[0].v[3 * i + k]); } }
    let s = 2.0 / ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    let level = match level_env {
        Some(l) => l.min(blocks.len() - 1),
        None => (1..blocks.len()).rfind(|&i| blocks[i].err * s * f_px / 1.5 <= 1.0).unwrap_or(0),
    };
    let (mut ep, mut ee): (Vec<f32>, Vec<u32>) = (vec![], vec![]);
    let mut ef: Vec<[u32; 3]> = vec![];
    if let Some((pts, e)) = &d.edges[0] {
        ep = pts.clone();
        for k in 0..ep.len() { ep[k] = ((ep[k] as f64 - (lo[k % 3] + hi[k % 3]) / 2.0) * s) as f32; }
        for w in e.chunks(6) { ef.push([w[3], w[4], w[5]]); ee.extend([w[0], w[1], w[2], 0x00d2_d2ff, 0, 0, 0, 0]); }
    }
    edge_bounds(&ep, &mut ee);
    // NOBOUNDS=1: every edge's sphere covers everything (no edge is rejected from its sphere), to measure the rejection
    if std::env::var("NOBOUNDS").is_ok() { for w in ee.chunks_mut(EW) { w[7] = 1e30f32.to_bits(); } }
    let bl = &blocks[level];
    let (nv, nt) = (bl.v.len() / 3, bl.t.len() / 3);
    let v: Vec<f64> = (0..3 * nv).map(|i| (bl.v[i] - (lo[i % 3] + hi[i % 3]) / 2.0) * s).collect();
    let (mut keys, mut perm) = (vec![0u128; nt], vec![0u32; nt]);
    if std::env::var("NOORDER").is_ok() { #[allow(clippy::needless_range_loop)] for k in 0..nt { perm[k] = k as u32; } } else { order(&v, &bl.t, &bl.face, &mut keys, &mut perm); }
    let mut t: Vec<u32> = (0..3 * nt).map(|i| bl.t[3 * perm[i / 3] as usize + i % 3]).collect();
    let (mut vnew, mut vold) = (vec![0u32; nv], vec![0u32; nv]);
    renumber(&mut t, &mut vnew, &mut vold);
    let v: Vec<f64> = (0..3 * nv).map(|i| v[3 * vold[i / 3] as usize + i % 3]).collect();
    let n = normals(&v, &t);
    // FLAT=1: no corner normals, flat shading
    let nc: Vec<i16> = if !bl.nc.is_empty() && std::env::var("FLAT").is_err() { (0..9 * nt).map(|i| bl.nc[9 * perm[i / 9] as usize + i % 9]).collect() } else { vec![] };
    let tf: Vec<u32> = (0..nt).map(|k| bl.face[perm[k] as usize]).collect();
    Flat { nv, nt, v, t, n, c: vec![0.7f32; 3 * nt], nc, ep, ee, ef, tf, level, levels: blocks.len() - 1 }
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
            let mut fr = Frame { color: std::slice::from_raw_parts_mut(pcol.get(), npx), depth: std::slice::from_raw_parts_mut(pdep.get(), 0), id: std::slice::from_raw_parts_mut(pid.get(), 0), clean: &mut [] };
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

/// EDGEAUDIT: replays the renderer's edge path edge by edge against the frame's depth: how many edges are in the file, how
/// many are rejected by their sphere (behind the eye / off screen / under a pixel), emit no segment, are hidden at every
/// pixel by the depth test, or are drawn (at least one pixel), with the pixels tested, drawn and hidden
fn audit(fl: &Flat, cam: &Cam, depth: &[f32], ids: &[i32], view: usize) {
    let mut own = (0u64, 0u64, 0usize, 0usize); // hidden pixels under the edge's own face / another face; edges hidden only under own faces / under others
    let ne = fl.ee.len() / EW;
    let w = cam.w as usize;
    let (mut c, mut kinds) = ([0usize; 8], [0usize; 3]);
    let (mut px_tested, mut px_drawn) = (0u64, 0u64);
    let mut gap = [0u64; 5];
    // ground truth by geometry: an edge point is visible when no triangle of the level crosses the ray from the eye to it
    // closer than `1 - tol` of the distance (both sides of every triangle: no culling, no depth buffer)
    let (r, t) = (&cam.r, &cam.t);
    let eye = [-(r[0] * t[0] + r[3] * t[1] + r[6] * t[2]), -(r[1] * t[0] + r[4] * t[1] + r[7] * t[2]), -(r[2] * t[0] + r[5] * t[1] + r[8] * t[2])];
    let blocked_at = |q: [f64; 3], tol: f64| -> bool {
        let d = [q[0] - eye[0], q[1] - eye[1], q[2] - eye[2]];
        for k in 0..fl.nt {
            let (a, b, c) = (3 * fl.t[3 * k] as usize, 3 * fl.t[3 * k + 1] as usize, 3 * fl.t[3 * k + 2] as usize);
            let v0 = [fl.v[a], fl.v[a + 1], fl.v[a + 2]];
            let e1 = [fl.v[b] - v0[0], fl.v[b + 1] - v0[1], fl.v[b + 2] - v0[2]];
            let e2 = [fl.v[c] - v0[0], fl.v[c + 1] - v0[1], fl.v[c + 2] - v0[2]];
            let pv = [d[1] * e2[2] - d[2] * e2[1], d[2] * e2[0] - d[0] * e2[2], d[0] * e2[1] - d[1] * e2[0]];
            let det = e1[0] * pv[0] + e1[1] * pv[1] + e1[2] * pv[2];
            if det.abs() < 1e-300 { continue; }
            let tv = [eye[0] - v0[0], eye[1] - v0[1], eye[2] - v0[2]];
            let u = (tv[0] * pv[0] + tv[1] * pv[1] + tv[2] * pv[2]) / det;
            if !(0.0..=1.0).contains(&u) { continue; }
            let qv = [tv[1] * e1[2] - tv[2] * e1[1], tv[2] * e1[0] - tv[0] * e1[2], tv[0] * e1[1] - tv[1] * e1[0]];
            let v = (d[0] * qv[0] + d[1] * qv[1] + d[2] * qv[2]) / det;
            if v < 0.0 || u + v > 1.0 { continue; }
            if (e2[0] * qv[0] + e2[1] * qv[1] + e2[2] * qv[2]) / det < 1.0 - tol { return true; }
        }
        false
    };
    // the world point of a pixel centre at view depth z
    let unproject = |px: f64, py: f64, z: f64| -> [f64; 3] {
        let (vx, vy) = ((px + 0.5 - cam.w as f64 / 2.0) * z / cam.f, -(py + 0.5 - cam.h as f64 / 2.0) * z / cam.f);
        // view = R p + t, with view z = -(row 3): p = R^T (view - t) where view = (vx, vy, -z)
        let v = [vx - t[0], vy - t[1], -z - t[2]];
        [r[0] * v[0] + r[3] * v[1] + r[6] * v[2], r[1] * v[0] + r[4] * v[1] + r[7] * v[2], r[2] * v[0] + r[5] * v[1] + r[8] * v[2]]
    };
    let mut false_hidden = (0u64, 0u64); // hidden pixels the ray cast calls visible (no triangle closer than 0.4% of the distance) / not
    let mut false_edges = 0usize; // edges with such pixels (and hidden everywhere)
    let truth = |e: usize, tol: f64| -> (usize, usize) {
        let wd = &fl.ee[EW * e..EW * e + EW];
        let (first, n) = (wd[0] as usize, wd[1] as usize);
        let (mut vis, mut all) = (0, 0);
        for i in 0..n {
            let q = [fl.ep[3 * (first + i)] as f64, fl.ep[3 * (first + i) + 1] as f64, fl.ep[3 * (first + i) + 2] as f64];
            // on screen
            let vz = -(r[6] * q[0] + r[7] * q[1] + r[8] * q[2] + t[2]);
            if vz <= NEAR { continue; }
            let (vx, vy) = (r[0] * q[0] + r[1] * q[1] + r[2] * q[2] + t[0], r[3] * q[0] + r[4] * q[1] + r[5] * q[2] + t[1]);
            let (sx, sy) = (cam.w as f64 / 2.0 + cam.f * vx / vz, cam.h as f64 / 2.0 - cam.f * vy / vz);
            if sx < 0.0 || sy < 0.0 || sx >= cam.w as f64 || sy >= cam.h as f64 { continue; }
            all += 1;
            let d = [q[0] - eye[0], q[1] - eye[1], q[2] - eye[2]];
            let mut blocked = false;
            for k in 0..fl.nt {
                let (a, b, c) = (3 * fl.t[3 * k] as usize, 3 * fl.t[3 * k + 1] as usize, 3 * fl.t[3 * k + 2] as usize);
                let v0 = [fl.v[a], fl.v[a + 1], fl.v[a + 2]];
                let e1 = [fl.v[b] - v0[0], fl.v[b + 1] - v0[1], fl.v[b + 2] - v0[2]];
                let e2 = [fl.v[c] - v0[0], fl.v[c + 1] - v0[1], fl.v[c + 2] - v0[2]];
                let pv = [d[1] * e2[2] - d[2] * e2[1], d[2] * e2[0] - d[0] * e2[2], d[0] * e2[1] - d[1] * e2[0]];
                let det = e1[0] * pv[0] + e1[1] * pv[1] + e1[2] * pv[2];
                if det.abs() < 1e-300 { continue; }
                let tv = [eye[0] - v0[0], eye[1] - v0[1], eye[2] - v0[2]];
                let u = (tv[0] * pv[0] + tv[1] * pv[1] + tv[2] * pv[2]) / det;
                if !(0.0..=1.0).contains(&u) { continue; }
                let qv = [tv[1] * e1[2] - tv[2] * e1[1], tv[2] * e1[0] - tv[0] * e1[2], tv[0] * e1[1] - tv[1] * e1[0]];
                let v = (d[0] * qv[0] + d[1] * qv[1] + d[2] * qv[2]) / det;
                if v < 0.0 || u + v > 1.0 { continue; }
                let tt = (e2[0] * qv[0] + e2[1] * qv[1] + e2[2] * qv[2]) / det;
                if tt < 1.0 - tol { blocked = true; break; }
            }
            if !blocked { vis += 1; }
        }
        (vis, all)
    };
    let tols = [0.004, 0.02];
    let mut matrix = [[0usize; 4]; 2]; // per tol: [truly visible & drawn, truly visible & not drawn, hidden & drawn, hidden & not drawn] (edges)
    let mut lost_pts = [0usize; 2];
    let (mut tested_k, mut drawn_k) = ([0u64; 3], [0u64; 3]);
    let mut buf = vec![Seg::default(); 4 + fl.ee.chunks(EW).map(|e| e[1] as usize).max().unwrap_or(0)];
    for e in 0..ne {
        let wd = &fl.ee[EW * e..EW * e + EW];
        let (n, kind) = (wd[1] as usize, wd[2] as usize);
        kinds[kind.min(2)] += 1;
        c[0] += 1;
        if n < 2 { c[1] += 1; continue; }
        let mut nr = 0usize;
        edges_into(&Edges { p: &fl.ep, e: &fl.ee }, &[], Paint::NONE, cam, 1.0, 0, &mut buf, e, e + 1, &mut nr);
        if nr == 0 {
            // which rule: the sphere (as `edges_into`), else the segments (clipped or off screen)
            let (cx, cy, cz) = (f32::from_bits(wd[4]), f32::from_bits(wd[5]), f32::from_bits(wd[6]));
            let (r, t) = (&cam.r, &cam.t);
            let (x, y, z) = (cx as f64, cy as f64, cz as f64);
            let (vx, vy, vz) = (r[0] * x + r[1] * y + r[2] * z + t[0], r[3] * x + r[4] * y + r[5] * z + t[1], -(r[6] * x + r[7] * y + r[8] * z + t[2]));
            let rad = f32::from_bits(wd[7]) as f64;
            if vz + rad <= NEAR { c[2] += 1; }
            else if vz - rad > NEAR {
                let rp = cam.f * rad * (1.0 + (vx * vx + vy * vy) / (vz * vz)).sqrt() / (vz - rad);
                let (sx, sy) = (cam.w as f64 / 2.0 + cam.f * vx / vz, cam.h as f64 / 2.0 - cam.f * vy / vz);
                if 2.0 * rp < 1.0 { c[3] += 1; } else if sx + rp < 0.0 || sx - rp > cam.w as f64 || sy + rp < 0.0 || sy - rp > cam.h as f64 { c[4] += 1; } else { c[5] += 1; }
            } else { c[5] += 1; }
            continue;
        }
        let (mut tested, mut drawn) = (0u64, 0u64);
        let mut ownpx = 0u64;
        let mut fh_edge = 0u64;
        for sg in &buf[..nr.min(buf.len())] {
            let (dx, dy) = (sg.x[1] - sg.x[0], sg.y[1] - sg.y[0]);
            let major_x = dx.abs() >= dy.abs();
            let (lo, hi) = if (major_x && sg.x[0] <= sg.x[1]) || (!major_x && sg.y[0] <= sg.y[1]) { (0, 1) } else { (1, 0) };
            let (l, h) = if major_x { (sg.x[lo], sg.x[hi]) } else { (sg.y[lo], sg.y[hi]) };
            let (a, b) = (((l - 0.5).ceil()) as i64, ((h - 0.5).floor()) as i64);
            let inv = 1.0 / (h - l);
            for i in a..=b {
                let k = (i as f32 + 0.5 - l) * inv;
                let (px, py) = if major_x { (i, (sg.y[lo] + k * (sg.y[hi] - sg.y[lo])).floor() as i64) } else { ((sg.x[lo] + k * (sg.x[hi] - sg.x[lo])).floor() as i64, i) };
                if px < 0 || py < 0 || px >= cam.w as i64 || py >= cam.h as i64 { continue; }
                let z = sg.z[lo] + k * (sg.z[hi] - sg.z[lo]);
                let d = depth[py as usize * w + px as usize];
                tested += 1;
                // the renderer's rule: `look.bias` plus the surface's depth change across the pixel inside the tile (`depth_slope`)
                let slope = if std::env::var("NOSLOPE").is_ok() { 0.0 } else {
                    let (tx0, ty0) = ((px as usize / TW) * TW, (py as usize / TH) * TH);
                    let (tx1, ty1) = ((tx0 + TW).min(w), (ty0 + TH).min(cam.h as usize));
                    let at = |ddx: i64, ddy: i64| -> f32 {
                        let (x, y) = (px + ddx, py + ddy);
                        if x < tx0 as i64 || y < ty0 as i64 || x >= tx1 as i64 || y >= ty1 as i64 { return f32::MAX; }
                        let n = depth[y as usize * w + x as usize];
                        if n <= 0.0 { f32::MAX } else { (n - d).abs() }
                    };
                    let axis = |a: f32, b: f32| { let m = a.min(b); if m == f32::MAX { 0.0 } else { m } };
                    if d <= 0.0 { 0.0 } else { axis(at(-1, 0), at(1, 0)).max(axis(at(0, -1), at(0, 1))) }
                };
                if z * (1.0 + cam.look.bias * d) + slope >= d { drawn += 1; } else {
                    // how far behind the surface (1/z relative): near misses are the depth test's tolerance, not occlusion
                    let rel = ((d - z) / d) as f64;
                    let k = if rel < 0.01 { 0 } else if rel < 0.02 { 1 } else if rel < 0.05 { 2 } else if rel < 0.1 { 3 } else { 4 };
                    gap[k] += 1;
                    if blocked_at(unproject(px as f64, py as f64, 1.0 / z as f64), 0.004) { false_hidden.1 += 1; } else { false_hidden.0 += 1; fh_edge += 1; }
                    let id = ids[py as usize * w + px as usize];
                    if std::env::var("PIXDBG").ok().and_then(|x| x.parse::<usize>().ok()) == Some(e) && (i - a) % 12 == 0 { println!("    edge {e} pixel ({px},{py}) edge 1/z {z:.5} surface 1/z {d:.5} (view z {:.5} vs {:.5}) front triangle {} face {}", 1.0 / z, 1.0 / d, ids[py as usize * w + px as usize], if ids[py as usize * w + px as usize] >= 0 { fl.tf[ids[py as usize * w + px as usize] as usize] as i64 } else { -1 }); }
                    let fa = fl.ef[e];
                    if id >= 0 && (fl.tf[id as usize] == fa[0] || fl.tf[id as usize] == fa[1]) { own.0 += 1; ownpx += 1; } else { own.1 += 1; }
                }
            }
        }
        px_tested += tested; px_drawn += drawn;
        for (ti, &tol) in tols.iter().enumerate() {
            let (vis, _) = truth(e, tol);
            let k = match (vis > 0, drawn > 0) { (true, true) => 0, (true, false) => 1, (false, true) => 2, _ => 3 };
            matrix[ti][k] += 1;
            if k == 1 { lost_pts[ti] += vis; if std::env::var("LISTLOST").is_ok() && ti == 0 { println!("  lost edge {e} (B-rep edge #{}, faces {} {}) {vis} visible points of {n}; {nr} segments, {tested} pixels tested, {} hidden under own face", fl.ef[e][2], fl.ef[e][0], fl.ef[e][1], ownpx); } }
        }
        tested_k[kind.min(2)] += tested; drawn_k[kind.min(2)] += drawn;
        if tested == 0 { c[6] += 1; } else if drawn == 0 { c[7] += 1; if ownpx > 0 { own.2 += 1; }
        if fh_edge > 0 { false_edges += 1; if std::env::var("LISTFH").is_ok() { println!("  falsely hidden edge {e} (B-rep edge #{}, kind {kind}, faces {} {}): {fh_edge} of {tested} pixels", fl.ef[e][2], fl.ef[e][0], fl.ef[e][1]); } } }
    }
    for (ti, &tol) in tols.iter().enumerate() { println!("  ray-cast truth (occluder closer than {:.1}% of the distance): edges truly visible and drawn {}, visible but NOT drawn {} ({} points), hidden but drawn {}, hidden and not drawn {}", tol * 100.0, matrix[ti][0], matrix[ti][1], lost_pts[ti], matrix[ti][2], matrix[ti][3]); }
    println!("  hidden pixels: {} are occluded by a triangle closer than 0.4% of the distance, {} are not (the depth test hides an edge that nothing covers); fully hidden edges with such pixels: {}", false_hidden.1, false_hidden.0, false_edges);
    let drawn_edges = c[0] - c[1] - c[2] - c[3] - c[4] - c[5] - c[6] - c[7];
    println!("edge audit view {view}: {} edges (sharp {}, smooth {}, boundary {}): degenerate {}, behind eye {}, under a pixel {}, off screen {}, no segment {}, segments but no pixel on screen {}, hidden at every pixel {}, drawn (>= 1 pixel) {}; pixels tested {} drawn {} hidden {} ({:.2}%); per kind drawn/tested sharp {}/{} smooth {}/{} boundary {}/{}; hidden pixels by 1/z gap behind the surface <1% {} <2% {} <5% {} <10% {} more {}; hidden pixels under the edge's own face {} under another face {}; fully hidden edges with some pixel under their own face {}",
        c[0], kinds[0], kinds[1], kinds[2], c[1], c[2], c[3], c[4], c[5], c[6], c[7], drawn_edges, px_tested, px_drawn, px_tested - px_drawn, 100.0 * (px_tested - px_drawn) as f64 / px_tested.max(1) as f64, drawn_k[0], tested_k[0], drawn_k[1], tested_k[1], drawn_k[2], tested_k[2], gap[0], gap[1], gap[2], gap[3], gap[4], own.0, own.1, own.2);
}
