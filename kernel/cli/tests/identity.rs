//! Identity vectors: the hashes the browser modules must reproduce. Synthetic inputs only (bodies made here, written as STEP in
//! memory; the committed CGM IR cube), so nothing needs the sample corpus. The native side checks that the worker count (1 vs 4)
//! and the chunk count of a frame change nothing; with `IDENTITY_OUT=dir` it also writes its inputs and hashes there, and
//! `kernel/wasm-brep/identity.mjs` (STEP, CGM, B-rep body, mesh) and `kernel/wasm/identity.mjs` (frame) run the WASM modules on
//! them and compare (CI: jobs `wasm`).
use brep::boolean::{boolean, Op};
use brep::geom::*;
use brep::make::{block, cone, cylinder, sphere};
use kcore::raster::*;
use std::fmt::Write as _;
use std::path::PathBuf;

const X: V = [1.0, 0.0, 0.0];
const Y: V = [0.0, 1.0, 0.0];
const Z: V = [0.0, 0.0, 1.0];
/// the display file's density (`set_density` of the WASM run): coarser than the page's, the point is equality, not looks
const DENSITY: brep::tess::Density = brep::tess::Density { sag_rel: 0.02, edge_ratio: 0.1 };

fn out_dir() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("IDENTITY_OUT")?);
    std::fs::create_dir_all(&d).unwrap();
    Some(d)
}

/// the lines of `native.tsv`: kind, name, hash (hex), note
#[derive(Default)]
struct Table(String);
impl Table {
    fn add(&mut self, kind: &str, name: &str, hash: u64, note: &str) { writeln!(self.0, "{kind}\t{name}\t{hash:016x}\t{note}").unwrap(); }
}

fn bodies() -> Vec<(&'static str, brep::topo::Body)> {
    let plate = block([0.0; 3], [1.0, 0.75, 0.25]);
    let drilled = boolean(&plate, &cylinder([0.5, 0.0, 0.0], 0.3, 1.0, X, Y, Z), Op::Difference, 1).0;
    vec![
        ("block", block([0.5, 0.25, 0.125], [1.0, 2.0, 0.5])),
        ("cylinder", cylinder([0.0, 0.0, 1.0], 2.0, 3.0, X, Y, Z)),
        ("sphere", sphere([1.0, 0.5, 0.25], 2.5).unwrap()),
        // no torus: its tessellation hits the triangle budget (200000 triangles, minutes), a known open defect
        ("pointed_cone", cone([0.0; 3], 2.0, 0.0, 3.0, X, Y, Z).unwrap()),
        ("frustum", cone([0.0; 3], 2.0, 1.0, 3.0, X, Y, Z).unwrap()),
        ("drilled_plate", drilled),
    ]
}

#[test]
fn step_import_and_mesh_do_not_depend_on_the_worker_count() {
    let out = out_dir();
    let mut table = Table::default();
    for (name, body) in bodies() {
        let raw = step::step_write::write(&body, &Default::default()).unwrap().bytes;
        let hash = |w: usize| {
            let im = step::from_bytes(&raw, w).unwrap_or_else(|e| panic!("{name}: {e}"));
            (brep::hash::body_hash(&im.body, im.diag, &im.unsupported), im.body.stats().to_string())
        };
        let (b1, b4) = (hash(1), hash(4));
        assert_eq!(b1, b4, "{name}: body hash, 1 vs 4 workers");
        let (m1, m4) = (step::hash::step_mesh_hash(&raw, 1).unwrap(), step::hash::step_mesh_hash(&raw, 4).unwrap());
        assert_eq!(m1, m4, "{name}: mesh hash, 1 vs 4 workers");
        let d = DENSITY;
        let (v1, v4) = (step::viewmesh::from_step(&raw, d.sag_rel, d.edge_ratio, 1).unwrap(), step::viewmesh::from_step(&raw, d.sag_rel, d.edge_ratio, 4).unwrap());
        assert!(v1.0 == v4.0, "{name}: display file, 1 vs 4 workers");
        if let Some(dir) = &out {
            std::fs::write(dir.join(format!("{name}.stp")), &raw).unwrap();
            table.add("body", name, b1.0, &b1.1);
            table.add("mesh", name, m1.0, &format!("{} triangles", m1.1));
            std::fs::write(dir.join(format!("{name}.view")), &v1.0).unwrap();
            table.add("view", name, kcore::hash_bytes(&v1.0), &v1.1);
        }
    }
    if let Some(dir) = out { append(&dir, &table); }
}

#[test]
fn cgm_ir_mesh_does_not_depend_on_the_worker_count() {
    let raw = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../cgmir/tests/data/synthetic_cube.cgmir")).unwrap();
    let (h1, t1) = cgmir::hash::cgm_mesh_hash(&raw, 1).unwrap();
    assert_eq!(cgmir::hash::cgm_mesh_hash(&raw, 4).unwrap(), (h1, t1), "1 vs 4 workers");
    if let Some(dir) = out_dir() {
        std::fs::write(dir.join("cube.cgmir"), &raw).unwrap();
        let mut t = Table::default();
        t.add("cgm", "cube", h1, &format!("{t1} triangles"));
        append(&dir, &t);
    }
}

fn append(dir: &std::path::Path, t: &Table) {
    // the two tests above run in parallel threads: one file each, joined by the script
    let name = format!("native.{}.tsv", t.0.lines().next().and_then(|l| l.split('\t').next()).unwrap_or("x"));
    std::fs::write(dir.join(name), &t.0).unwrap();
}

// ---- raster frame ---------------------------------------------------------------------------------------------------

/// UV sphere: f32 positions, triangles, unit triangle normals (f64)
fn sphere_mesh(r: f64, nu: usize, nv: usize) -> (Vec<f32>, Vec<u32>, Vec<f64>) {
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
    let v32: Vec<f32> = v.iter().map(|&x| x as f32).collect();
    let mut n = vec![];
    for k in 0..t.len() / 3 {
        let p = |q: usize| [0, 1, 2].map(|c| v32[3 * t[3 * k + q] as usize + c] as f64);
        let (a, b, c) = (p(0), p(1), p(2));
        let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let x = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let l = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        n.extend(x.map(|q| if l > 0.0 { q / l } else { 0.0 }));
    }
    (v32, t, n)
}

fn camera(ax: f64, ay: f64, dist: f64, w: u32, h: u32, flags: u32) -> Cam {
    let (cx, sx, cy, sy) = (ax.cos(), ax.sin(), ay.cos(), ay.sin());
    let (ntx, nty) = ((w as usize).div_ceil(TW) as u32, (h as usize).div_ceil(TH) as u32);
    Cam { r: [cy, 0.0, sy, sx * sy, cx, -sx * cy, -cx * sy, sx, cx * cy], t: [0.0, 0.0, -dist], f: (h as f64 / 2.0) / 0.4f64.tan(), w, h, flags: flags | KEEP_DEPTH, frame: 1, ntx, nty, look: Look::default() }
}

/// the frame (colour, depth and id columns, as one block) of the triangles split into `nch` chunks
fn frame(v32: &[f32], t: &[u32], n: &[f64], cam: Cam, nch: usize) -> Vec<u8> {
    let (nv, nt) = (v32.len() / 3, t.len() / 3);
    let c = vec![0.6f32; 3 * nt];
    let m = Mesh { v32, org: [0.0; 3], sc: 1.0, v: &[], t, n, c: &c, nc: &[] };
    let mut cl = vec![Cluster::default(); nt.div_ceil(CL)];
    clusters(&m, &[], &mut cl);
    let tiles = (cam.ntx * cam.nty) as usize;
    let ncl = nt.div_ceil(CL);
    let ranges: Vec<(usize, usize)> = (0..nch).map(|i| ((CL * (ncl * i / nch)).min(nt), (CL * (ncl * (i + 1) / nch)).min(nt))).collect();
    type Store = (Vec<Rec>, Vec<u32>, Vec<u32>, u32, Vec<Seg>, Vec<u32>, Vec<u32>, u32);
    let mut store: Vec<Store> = ranges.iter().map(|&(a, b)| (vec![Rec::default(); RECS_PER_TRI * (b - a)], vec![0; tiles + 1], vec![0; 8 * (b - a) * tiles + 64], 0, vec![Seg::default(); 1], vec![0; tiles + 1], vec![0; 64], 0)).collect();
    let mut chunks = vec![];
    for (s, &(a, b)) in store.iter_mut().zip(&ranges) {
        let mut cache = vec![Vtx::default(); nv];
        let mut bins = Bins { rec: &mut s.0, start: &mut s.1, list: &mut s.2, need: &mut s.3, seg: &mut s.4, sstart: &mut s.5, slist: &mut s.6, sneed: &mut s.7 };
        bin(&m, &cl, &cam, &mut cache, &mut bins, a, b);
        assert!(*bins.need as usize <= bins.list.len());
        bins.sstart.fill(0);
        *bins.sneed = 0;
        chunks.push(bins);
    }
    let npx = (cam.w * cam.h) as usize;
    let (mut col, mut dep, mut id) = (vec![0u32; npx], vec![0f32; npx], vec![0i32; npx]);
    let mut fr = Frame { color: &mut col, depth: &mut dep, id: &mut id, clean: &mut [] };
    for tile in 0..tiles { draw_tile(&cam, &chunks, &mut fr, tile); }
    col.iter().flat_map(|x| x.to_le_bytes()).chain(dep.iter().flat_map(|x| x.to_le_bytes())).chain(id.iter().flat_map(|x| x.to_le_bytes())).collect()
}

fn cam_bytes(c: &Cam) -> Vec<u8> {
    // repr(C), no padding: f64 r[9] t[3] f, u32 w h flags frame ntx nty, then the look (f32 and u32 words)
    let mut b = vec![];
    for x in c.r.iter().chain(&c.t).chain(&[c.f]) { b.extend(x.to_le_bytes()); }
    for x in [c.w, c.h, c.flags, c.frame, c.ntx, c.nty] { b.extend(x.to_le_bytes()); }
    let l = &c.look;
    for x in l.light.iter().chain(&[l.ambient, l.spec]) { b.extend(x.to_le_bytes()); }
    b.extend(l.shine.to_le_bytes());
    for x in [l.bias, l.smooth].iter().chain(&l.top).chain(&[l.pad1]).chain(&l.bottom).chain(&[l.pad2]).chain(&l.edge).chain(&[l.pad3]) { b.extend(x.to_le_bytes()); }
    assert_eq!(b.len(), std::mem::size_of::<Cam>());
    b
}

#[test]
fn raster_frame_does_not_depend_on_the_chunk_count() {
    let (v, t, n) = sphere_mesh(0.8, 40, 23);
    // file: u32 nv, nt, views; f32 positions; u32 triangles; f64 normals; per view: Cam bytes, u64 frame hash
    let mut file = vec![];
    for x in [v.len() / 3, t.len() / 3, 4] { file.extend((x as u32).to_le_bytes()); }
    for x in &v { file.extend(x.to_le_bytes()); }
    for x in &t { file.extend(x.to_le_bytes()); }
    for x in &n { file.extend(x.to_le_bytes()); }
    let mut table = Table::default();
    for (k, &(ax, ay, dist, flags)) in [(0.3, 0.2, 2.5, 1), (1.1, -0.7, 1.0, 1), (0.0, 0.0, 0.5, 0), (2.0, 1.0, 3.0, 1)].iter().enumerate() {
        let cam = camera(ax, ay, dist, 173, 129, flags);
        let a = frame(&v, &t, &n, cam, 1);
        for nch in [4, 3] { assert!(a == frame(&v, &t, &n, cam, nch), "view {k}: {nch} chunks differ"); }
        assert!(a.iter().any(|&b| b != 0), "view {k}: empty frame");
        let h = kcore::hash_bytes(&a);
        file.extend(cam_bytes(&cam));
        file.extend(h.to_le_bytes());
        table.add("frame", &format!("sphere{k}"), h, "");
    }
    if let Some(dir) = out_dir() {
        std::fs::write(dir.join("sphere.frames"), &file).unwrap();
        std::fs::write(dir.join("native.frame.tsv"), &table.0).unwrap();
    }
}
