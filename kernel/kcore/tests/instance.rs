//! kcore::instance: a scene of parts placed by instances draws the frame the same scene baked into one mesh draws (bit for
//! bit where the placement is exact), does not depend on how instances are split into chunks, and drops instances outside
//! the view before binning any triangle.
use kcore::instance::*;
use kcore::raster::*;

/// UV sphere of radius r: positions, triangles (counter-clockwise from outside), unit normals
fn sphere(r: f64, nu: usize, nv: usize) -> (Vec<f64>, Vec<u32>, Vec<f64>) {
    let mut v = vec![0.0, 0.0, r];
    for i in 1..nv {
        let th = std::f64::consts::PI * i as f64 / nv as f64;
        for j in 0..nu {
            let ph = 2.0 * std::f64::consts::PI * j as f64 / nu as f64;
            v.extend([r * th.sin() * ph.cos(), r * th.sin() * ph.sin(), r * th.cos()]);
        }
    }
    v.extend([0.0, 0.0, -r]);
    let (top, bot) = (0u32, (v.len() / 3 - 1) as u32);
    let ring = |i: usize, j: usize| (1 + (i - 1) * nu + j % nu) as u32;
    let mut t = vec![];
    for j in 0..nu { t.extend([top, ring(1, j), ring(1, j + 1)]); }
    for i in 1..nv - 1 {
        for j in 0..nu {
            t.extend([ring(i, j), ring(i + 1, j), ring(i + 1, j + 1)]);
            t.extend([ring(i, j), ring(i + 1, j + 1), ring(i, j + 1)]);
        }
    }
    for j in 0..nu { t.extend([ring(nv - 1, j), bot, ring(nv - 1, j + 1)]); }
    let n = normals(&v, &t);
    (v, t, n)
}

fn normals(v: &[f64], t: &[u32]) -> Vec<f64> {
    let mut n = vec![];
    for k in 0..t.len() / 3 {
        let p = |q: usize| [v[3 * t[3 * k + q] as usize], v[3 * t[3 * k + q] as usize + 1], v[3 * t[3 * k + q] as usize + 2]];
        let (a, b, c) = (p(0), p(1), p(2));
        let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let x = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let l = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        n.extend(x.map(|q| if l > 0.0 { q / l } else { 0.0 }));
    }
    n
}

/// one part's data: mesh columns, per-triangle part-local face, corner normals (snorm, optional), edge points and words
struct PartData { v: Vec<f64>, t: Vec<u32>, n: Vec<f64>, face: Vec<u32>, nc: Vec<i16>, ep: Vec<f32>, ew: Vec<u32>, ef: Vec<u32>, nf: u32 }

fn part(r: f64, nu: usize, nv: usize, faces: u32, smooth: bool) -> PartData {
    let (v, t, n) = sphere(r, nu, nv);
    let face: Vec<u32> = (0..t.len() / 3).map(|k| k as u32 % faces).collect();
    let nc = if smooth {
        t.iter().flat_map(|&i| { let p = &v[3 * i as usize..3 * i as usize + 3]; let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt(); p.iter().map(|x| (x / l * 32767.0).round() as i16).collect::<Vec<_>>() }).collect()
    } else { vec![] };
    // the equator and a meridian as edges
    let circle = |f: &dyn Fn(f64) -> [f32; 3]| (0..=48).flat_map(|i| f(2.0 * std::f64::consts::PI * i as f64 / 48.0)).collect::<Vec<f32>>();
    let mut ep = circle(&|a| [r as f32 * a.cos() as f32, r as f32 * a.sin() as f32, 0.0]);
    ep.extend(circle(&|a| [r as f32 * a.cos() as f32, 0.0, r as f32 * a.sin() as f32]));
    let mut ew = vec![0, 49, 0, 0, 0, 0, 0, 0, 49, 49, 1, 0, 0, 0, 0, 0];
    edge_bounds(&ep, &mut ew);
    PartData { v, t, n, face, nc, ep, ew, ef: vec![0, 1], nf: faces }
}

/// a placement: rotation matrix (row-major), scale, translation
fn inst(rot: [f64; 9], s: f64, t: [f64; 3], p: usize, parts: &[PartData], first: &mut (u32, u32)) -> Inst {
    let i = Inst { m: rot.map(|x| x * s), t, s, part: p as u32, face0: first.0, tri0: first.1, pad: 0 };
    first.0 += parts[p].nf;
    first.1 += (parts[p].t.len() / 3) as u32;
    i
}

fn rx(a: f64) -> [f64; 9] { [1.0, 0.0, 0.0, 0.0, a.cos(), -a.sin(), 0.0, a.sin(), a.cos()] }
const ID: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
/// x -> y -> z -> x: a rotation whose entries are exact
const CYC: [f64; 9] = [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
/// a quarter turn about z
const QZ: [f64; 9] = [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// a palette of distinct colours, two words per face (triangles, edges)
fn palette(nf: u32) -> Vec<u32> { (0..2 * nf).map(|k| 0x0010_2030 + 0x0007_0b05 * (k % 23) + 0x1111 * (k / 23)).collect() }

struct Out { color: Vec<u32>, depth: Vec<f32>, id: Vec<i32> }

/// the instances placed into one baked mesh (positions, normals rotated; edges placed in f32)
struct Baked { v: Vec<f64>, t: Vec<u32>, n: Vec<f64>, c: Vec<f32>, nc: Vec<i16>, ep: Vec<f32>, ew: Vec<u32> }

fn bake(parts: &[PartData], insts: &[Inst], pal: &[u32], quant: bool) -> Baked {
    let mut b = Baked { v: vec![], t: vec![], n: vec![], c: vec![], nc: vec![], ep: vec![], ew: vec![] };
    for i in insts {
        let p = &parts[i.part as usize];
        let v0 = (b.v.len() / 3) as u32;
        let place = |q: &[f64]| [0, 1, 2].map(|a| i.m[3 * a] * q[0] + i.m[3 * a + 1] * q[1] + i.m[3 * a + 2] * q[2] + i.t[a]);
        for q in p.v.chunks(3) { b.v.extend(place(q)); }
        b.t.extend(p.t.iter().map(|x| x + v0));
        for (k, &f) in p.face.iter().enumerate() {
            let g = pal[2 * (i.face0 + f) as usize];
            b.c.extend([0, 8, 16].map(|s| ((g >> s) & 255) as f32 / 255.0));
            let _ = k;
        }
        for q in p.nc.chunks(3) {
            let n = [q[0], q[1], q[2]].map(|x| x as f64 / 32767.0);
            let r = [0, 1, 2].map(|a| (i.m[3 * a] * n[0] + i.m[3 * a + 1] * n[1] + i.m[3 * a + 2] * n[2]) / i.s);
            b.nc.extend(r.map(|x| if quant { (x * 32767.0).round() as i16 } else { (x * 32767.0) as i16 }));
        }
        let e0 = (b.ep.len() / 3) as u32;
        for q in p.ep.chunks(3) { b.ep.extend(place(&[q[0] as f64, q[1] as f64, q[2] as f64]).map(|x| x as f32)); }
        for (e, w) in p.ew.chunks(8).enumerate() { b.ew.extend([w[0] + e0, w[1], w[2], pal[2 * (i.face0 + p.ef[e]) as usize + 1]]); }
    }
    b.n = normals(&b.v, &b.t);
    b
}

fn render_baked(b: &Baked, cam: Cam, nch: usize) -> Out {
    let (nv, nt) = (b.v.len() / 3, b.t.len() / 3);
    let m = Mesh { v32: &[], org: [0.0; 3], sc: 1.0, v: &b.v, t: &b.t, n: &b.n, c: &b.c, nc: &b.nc };
    let mut words: Vec<u32> = b.ew.chunks(4).flat_map(|w| [w[0], w[1], w[2], w[3], 0, 0, 0, 0]).collect();
    edge_bounds(&b.ep, &mut words);
    let es = Edges { p: &b.ep, e: &words };
    let ne = words.len() / EW;
    let mut cl = vec![Cluster::default(); nt.div_ceil(CL)];
    clusters(&m, &[], &mut cl);
    let (ntx, nty) = ((cam.w as usize).div_ceil(TW), (cam.h as usize).div_ceil(TH));
    let cam = Cam { ntx: ntx as u32, nty: nty as u32, flags: cam.flags | KEEP_DEPTH, ..cam };
    let ncl = nt.div_ceil(CL);
    let ranges: Vec<(usize, usize)> = (0..nch).map(|i| ((CL * (ncl * i / nch)).min(nt), (CL * (ncl * (i + 1) / nch)).min(nt))).collect();
    let nseg: usize = (0..ne).map(|e| words[EW * e + 1] as usize).sum::<usize>() + 64;
    let ntl = ntx * nty;
    let mut store: Vec<Store> = ranges.iter().map(|&(a, z)| Store::new(RECS_PER_TRI * (z - a), 8 * (z - a) * ntl + 64, nseg, ntl)).collect();
    let mut chunks = vec![];
    for (i, (s, &(a, z))) in store.iter_mut().zip(&ranges).enumerate() {
        let mut cache = vec![Vtx::default(); nv];
        let mut bins = s.bins();
        bin(&m, &cl, &cam, &mut cache, &mut bins, a, z);
        assert!(*bins.need as usize <= bins.list.len());
        bin_edges(&es, &cam, &mut bins, ne * i / nch, ne * (i + 1) / nch);
        chunks.push(bins);
    }
    draw(&cam, &chunks)
}

struct Store { rec: Vec<Rec>, start: Vec<u32>, list: Vec<u32>, need: u32, seg: Vec<Seg>, sstart: Vec<u32>, slist: Vec<u32>, sneed: u32 }
impl Store {
    fn new(nrec: usize, nlist: usize, nseg: usize, ntl: usize) -> Store {
        Store { rec: vec![Rec::default(); nrec], start: vec![0; ntl + 1], list: vec![0; nlist], need: 0, seg: vec![Seg::default(); nseg], sstart: vec![0; ntl + 1], slist: vec![0; nseg * ntl + 64], sneed: 0 }
    }
    fn bins(&mut self) -> Bins<'_> {
        Bins { rec: &mut self.rec, start: &mut self.start, list: &mut self.list, need: &mut self.need, seg: &mut self.seg, sstart: &mut self.sstart, slist: &mut self.slist, sneed: &mut self.sneed }
    }
}

fn draw(cam: &Cam, chunks: &[Bins]) -> Out {
    let npx = (cam.w * cam.h) as usize;
    let mut o = Out { color: vec![0; npx], depth: vec![0.0; npx], id: vec![0; npx] };
    let mut fr = Frame { color: &mut o.color, depth: &mut o.depth, id: &mut o.id, clean: &mut [] };
    for tile in 0..(cam.ntx * cam.nty) as usize { draw_tile(cam, chunks, &mut fr, tile); }
    o
}

/// the scene through `bin_scene`, the instances dealt to `nch` chunks round robin; also returns the records binned
fn render_scene(parts: &[PartData], insts: &[Inst], pal: &[u32], cam: Cam, nch: usize) -> (Out, usize) {
    let (ntx, nty) = ((cam.w as usize).div_ceil(TW), (cam.h as usize).div_ceil(TH));
    let cam = Cam { ntx: ntx as u32, nty: nty as u32, flags: cam.flags | KEEP_DEPTH | KEYED_EDGES, ..cam };
    let ntl = ntx * nty;
    // the parts' derived data, vertex caches laid out one after the other
    let mut cls: Vec<Vec<Cluster>> = vec![];
    let mut edge_words: Vec<Vec<u32>> = vec![];
    for p in parts {
        let m = Mesh { v32: &[], org: [0.0; 3], sc: 1.0, v: &p.v, t: &p.t, n: &p.n, c: &[], nc: &p.nc };
        let mut cl = vec![Cluster::default(); (p.t.len() / 3).div_ceil(CL)];
        clusters(&m, &[], &mut cl);
        cls.push(cl);
        edge_words.push(p.ew.clone());
    }
    let ps: Vec<Part> = parts.iter().enumerate().scan(0usize, |off, (k, p)| {
        let part = Part {
            mesh: Mesh { v32: &[], org: [0.0; 3], sc: 1.0, v: &p.v, t: &p.t, n: &p.n, c: &[], nc: &p.nc },
            face: &p.face,
            cl: &cls[k],
            bound: part_bound(&p.v, &p.ep),
            edges: Edges { p: &p.ep, e: &edge_words[k] },
            ef: &p.ef,
            cache: *off,
        };
        *off += p.v.len() / 3 + 1;
        Some(part)
    }).collect();
    let cache_len: usize = parts.iter().map(|p| p.v.len() / 3 + 1).sum();
    let nt_all: usize = insts.iter().map(|i| parts[i.part as usize].t.len() / 3).sum();
    let nseg: usize = insts.iter().map(|i| parts[i.part as usize].ew.chunks(8).map(|w| w[1] as usize).sum::<usize>()).sum::<usize>() + 64;
    let mut store: Vec<Store> = (0..nch).map(|_| Store::new(RECS_PER_TRI * nt_all, 8 * nt_all * ntl + 64, nseg, ntl)).collect();
    let mut caches: Vec<Vec<Vtx>> = (0..nch).map(|_| vec![Vtx::default(); cache_len]).collect();
    let mut chunks = vec![];
    for (i, (s, c)) in store.iter_mut().zip(caches.iter_mut()).enumerate() {
        let mine: Vec<u32> = (0..insts.len() as u32).filter(|k| *k as usize % nch == i).collect();
        let mut bins = s.bins();
        bin_scene(&ps, insts, &mine, c, pal, &cam, &mut bins);
        assert!(*bins.need as usize <= bins.list.len() && *bins.sneed as usize <= bins.slist.len());
        chunks.push(bins);
    }
    let records = chunks.iter().map(|b| *b.need as usize).sum();
    (draw(&cam, &chunks), records)
}

fn cam(ax: f64, ay: f64, dist: f64, w: u32, h: u32, flags: u32) -> Cam {
    let (cx, sx, cy, sy) = (ax.cos(), ax.sin(), ay.cos(), ay.sin());
    let mut c = Cam { r: [cy, 0.0, sy, sx * sy, cx, -sx * cy, -cx * sy, sx, cx * cy], t: [0.0, 0.0, -dist], f: (h as f64 / 2.0) / 0.4f64.tan(), w, h, flags, frame: 1, ntx: 0, nty: 0, look: Look::default() };
    c.look.bias = 0.02;
    c
}

fn same(a: &Out, b: &Out) -> bool { a.color == b.color && a.id == b.id && a.depth == b.depth }

/// two parts, five instances (one behind the eye's far side, off screen); placements exact in floating point
fn exact_scene() -> (Vec<PartData>, Vec<Inst>, Vec<u32>) {
    let parts = vec![part(0.5, 24, 13, 3, false), part(0.3, 18, 9, 2, false)];
    let mut at = (0, 0);
    let insts = vec![
        inst(ID, 1.0, [-1.0, 0.0, 0.0], 0, &parts, &mut at),
        inst(CYC, 0.5, [0.25, 0.5, 0.0], 0, &parts, &mut at),
        inst(QZ, 1.0, [1.0, 0.0, -0.5], 1, &parts, &mut at),
        inst(ID, 2.0, [0.0, -1.5, 0.0], 0, &parts, &mut at),
        inst(ID, 1.0, [50.0, 0.0, 0.0], 1, &parts, &mut at),
        inst(CYC, 1.0, [0.0, 0.75, 0.5], 1, &parts, &mut at),
    ];
    let pal = palette(at.0);
    (parts, insts, pal)
}

#[test]
fn scene_draws_what_the_baked_scene_draws() {
    let (parts, insts, pal) = exact_scene();
    let baked = bake(&parts, &insts, &pal, true);
    for (k, &(ax, ay, dist, flags)) in [(0.3, 0.2, 4.0, 3), (1.1, -0.7, 3.0, 3), (0.0, 0.0, 2.0, 2), (2.0, 1.0, 5.0, 1), (0.5, 0.4, 1.0, 3)].iter().enumerate() {
        let c = cam(ax, ay, dist, 173, 129, flags);
        let reference = render_baked(&baked, c, 1);
        assert!(reference.color.iter().any(|&q| q != reference.color[0]), "view {k}: empty frame");
        for nch in [1, 2, 3, 4] {
            let (s, _) = render_scene(&parts, &insts, &pal, c, nch);
            assert!(same(&reference, &s), "view {k}: scene on {nch} chunks differs from the baked scene in {} pixels", s.color.iter().zip(&reference.color).filter(|(a, b)| a != b).count());
        }
    }
}

#[test]
fn scene_does_not_depend_on_the_split_with_rotations_and_normals() {
    let parts = vec![part(0.5, 30, 15, 4, true), part(0.3, 20, 11, 2, true)];
    let mut at = (0, 0);
    let insts: Vec<Inst> = (0..9).map(|k| inst(rx(0.4 * k as f64), 0.6 + 0.1 * (k % 3) as f64, [k as f64 * 0.3 - 1.2, (k % 3) as f64 * 0.5 - 0.5, -0.2 * (k % 4) as f64], k % 2, &parts, &mut at)).collect();
    let pal = palette(at.0);
    for (k, &(ax, ay, dist)) in [(0.3, 0.2, 4.0), (1.1, -0.7, 2.5)].iter().enumerate() {
        let c = cam(ax, ay, dist, 150, 110, 3);
        let (a, _) = render_scene(&parts, &insts, &pal, c, 1);
        for nch in [2, 3, 4] {
            let (b, _) = render_scene(&parts, &insts, &pal, c, nch);
            assert!(same(&a, &b), "view {k}: {nch} chunks differ");
        }
        // the baked scene (normals rotated and quantized again, as a baking writer does) agrees up to that rounding
        let baked = bake(&parts, &insts, &pal, true);
        let r = render_baked(&baked, c, 2);
        let diff = a.color.iter().zip(&r.color).filter(|(x, y)| x != y).count();
        assert!(diff * 100 < a.color.len(), "view {k}: {diff} of {} pixels differ from the baked scene", a.color.len());
    }
}

#[test]
fn instances_outside_the_view_bin_nothing() {
    let (parts, insts, pal) = exact_scene();
    let c = cam(0.3, 0.2, 4.0, 160, 120, 3);
    // only the instance 50 units to the side, and only the one behind the eye
    let far = [insts[4]];
    let (_, records) = render_scene(&parts, &far, &pal, c, 1);
    assert_eq!(records, 0, "an instance off screen bins triangles");
    let mut behind = insts[0];
    behind.t = [0.0, 0.0, 30.0];
    let (o, records) = render_scene(&parts, &[behind], &pal, c, 1);
    assert_eq!(records, 0, "an instance behind the eye bins triangles");
    assert!(o.id.iter().all(|&i| i < 0));
    let (_, records) = render_scene(&parts, &insts[..1], &pal, c, 1);
    assert!(records > 0);
}

#[test]
fn many_instances_reuse_the_vertex_cache_of_their_part() {
    // the same part at 40 places in one chunk: the cache holds one instance's vertices at a time, so a wrong stamp shows as
    // vertices of another instance
    let parts = vec![part(0.2, 16, 9, 2, false)];
    let mut at = (0, 0);
    let insts: Vec<Inst> = (0..40).map(|k| inst(ID, 1.0, [(k % 8) as f64 * 0.5 - 1.75, (k / 8) as f64 * 0.5 - 1.0, 0.0], 0, &parts, &mut at)).collect();
    let pal = palette(at.0);
    let baked = bake(&parts, &insts, &pal, true);
    let c = cam(0.2, 0.1, 5.0, 200, 120, 3);
    let reference = render_baked(&baked, c, 1);
    for nch in [1, 3] {
        let (s, _) = render_scene(&parts, &insts, &pal, c, nch);
        assert!(same(&reference, &s), "{nch} chunks");
    }
    // 40 instances drawn twice in a row (epochs keep counting)
    let (a, _) = render_scene(&parts, &insts, &pal, c, 1);
    assert!(same(&a, &reference));
}
