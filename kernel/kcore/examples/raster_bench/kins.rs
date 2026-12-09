//! The instanced mesh file ("KINS", format in brep::inst_file) as a scene for `kcore::instance`.
use super::{normals, Caps, Ch, Flat, Work};
use kcore::instance::*;
use kcore::raster::*;
use std::collections::HashMap;
use std::sync::RwLock;

pub fn is_kins(b: &[u8]) -> bool { b.len() >= 8 && &b[..4] == b"KINS" }

/// one part at the chosen level, prepared as the page prepares a mesh (draw order, renumbered vertices, normals, clusters)
pub struct PartBuf { v: Vec<f64>, t: Vec<u32>, n: Vec<f64>, face: Vec<u32>, nc: Vec<i16>, ep: Vec<f32>, ew: Vec<u32>, ef: Vec<u32>, cl: Vec<Cluster> }

pub struct Kins { pub parts: Vec<PartBuf>, pub insts: Vec<Inst>, pal: Vec<u32>, pub level: usize, pub levels: usize }

/// the file at the detail level the page would pick (the coarsest whose error projected at the nearest point of the model stays
/// within a pixel; the model is scaled to diagonal 2 at distance 2.5); `level_env` forces one
pub fn load(b: &[u8], f_px: f64, level_env: Option<usize>) -> Kins {
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let d = |o: usize| f64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    assert_eq!(u(4), 1, "KINS version");
    let (np, ni, nl, nfaces) = (u(8) as usize, u(12) as usize, u(16) as usize, u(20));
    let lo = [d(28), d(36), d(44)];
    let hi = [d(52), d(60), d(68)];
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let s = 2.0 / ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    // the blocks: (offset, vertices, triangles) per level and part
    let mut off = 76;
    let (mut errs, mut blocks) = (vec![], vec![vec![(0usize, 0usize, 0usize); np]; nl]);
    for l in 0..nl {
        errs.push(f(off) as f64);
        off += 4;
        for p in 0..np {
            let (nv, nt) = (u(off) as usize, u(off + 4) as usize);
            blocks[l][p] = (off + 8, nv, nt);
            off += 8 + 12 * nv + 16 * nt;
        }
    }
    let level = match level_env {
        Some(l) => l.min(nl - 1),
        None => (1..nl).filter(|&i| errs[i] * s * f_px / 1.5 <= 1.0).last().unwrap_or(0),
    };
    let (mut inst_at, mut nrm_at, mut edge_at) = (0, None, None);
    while off + 8 <= b.len() {
        let (tag, len) = (&b[off..off + 4], u(off + 4) as usize);
        match tag { b"INST" => inst_at = off + 8, b"NRML" => nrm_at = Some(off + 8), b"EDGE" => edge_at = Some(off + 8), _ => {} }
        off += 8 + len;
    }
    // NONC=1: flat shading (no corner normals), where the placed mesh and the instances agree exactly
    let nrm_at = if std::env::var("NONC").is_ok() { None } else { nrm_at };
    // corner normals: levels one after the other, each its parts one after the other
    let mut nq = nrm_at.map(|o| o + 18 * blocks[..level].iter().flatten().map(|b| b.2).sum::<usize>());
    // edges per part
    let mut edges = vec![(vec![], vec![], vec![]); np];
    if let Some(mut o) = edge_at {
        for e in edges.iter_mut() {
            let (npt, ne) = (u(o) as usize, u(o + 4) as usize);
            let ep: Vec<f32> = (0..3 * npt).map(|i| f(o + 8 + 4 * i)).collect();
            let q = o + 8 + 12 * npt;
            let (mut ew, mut ef) = (vec![], vec![]);
            for k in 0..ne { ew.extend([u(q + 24 * k), u(q + 24 * k + 4), u(q + 24 * k + 8), 0x00d2_d2ff, 0, 0, 0, 0]); ef.push(u(q + 24 * k + 12)); }
            edge_bounds(&ep, &mut ew);
            *e = (ep, ew, ef);
            o = q + 24 * ne;
        }
    }
    let mut parts = vec![];
    for p in 0..np {
        let (at, nv, nt) = blocks[level][p];
        let v0: Vec<f64> = (0..3 * nv).map(|i| f(at + 4 * i) as f64).collect();
        let t0: Vec<u32> = (0..3 * nt).map(|i| u(at + 12 * nv + 4 * i)).collect();
        let face0: Vec<u32> = (0..nt).map(|i| u(at + 12 * nv + 12 * nt + 4 * i)).collect();
        let (mut keys, mut perm) = (vec![0u128; nt], vec![0u32; nt]);
        order(&v0, &t0, &face0, &mut keys, &mut perm);
        let mut t: Vec<u32> = (0..3 * nt).map(|i| t0[3 * perm[i / 3] as usize + i % 3]).collect();
        let (mut vnew, mut vold) = (vec![0u32; nv], vec![0u32; nv]);
        renumber(&mut t, &mut vnew, &mut vold);
        let v: Vec<f64> = (0..3 * nv).map(|i| v0[3 * vold[i / 3] as usize + i % 3]).collect();
        let face: Vec<u32> = perm.iter().map(|&k| face0[k as usize]).collect();
        let n = normals(&v, &t);
        let nc: Vec<i16> = match nq {
            Some(q) => {
                let raw: Vec<i16> = (0..9 * nt).map(|i| i16::from_le_bytes(b[q + 2 * i..q + 2 * i + 2].try_into().unwrap())).collect();
                (0..9 * nt).map(|i| raw[9 * perm[i / 9] as usize + i % 9]).collect()
            }
            None => vec![],
        };
        if let Some(q) = nq.as_mut() { *q += 18 * nt; }
        let m = Mesh { v: &v, t: &t, n: &n, c: &[], nc: &nc };
        let mut cl = vec![Cluster::default(); nt.div_ceil(CL)];
        clusters(&m, &[], &mut cl);
        let (ep, ew, ef) = std::mem::take(&mut edges[p]);
        parts.push(PartBuf { v, t, n, face, nc, ep, ew, ef, cl });
    }
    // instances in the model scaled to diagonal 2 about the origin: world = s (m p + t - centre)
    let mut tri0 = 0u32;
    let insts: Vec<Inst> = (0..ni).map(|i| {
        let o = inst_at + 104 * i;
        let m: [f64; 9] = std::array::from_fn(|k| s * d(o + 8 + 8 * k));
        let t: [f64; 3] = std::array::from_fn(|k| s * (d(o + 80 + 8 * k) - centre[k]));
        let part = u(o) as usize;
        let sc = (m[0] * m[0] + m[3] * m[3] + m[6] * m[6]).sqrt();
        let inst = Inst { m, t, s: sc, part: part as u32, face0: u(o + 4), tri0, pad: 0 };
        tri0 += (parts[part].t.len() / 3) as u32;
        inst
    }).collect();
    let nf = nfaces as usize;
    let q = byte(0.7);
    let mut pal = vec![0u32; 2 * nf];
    for g in 0..nf { pal[2 * g] = q | q << 8 | q << 16; pal[2 * g + 1] = 0x00d2_d2ff; }
    Kins { parts, insts, pal, level, levels: nl - 1 }
}

impl Kins {
    /// the same scene placed into one mesh in the instances' order (the parts' triangle order is kept, so triangle ids agree), as
    /// a `Flat` for the baked path. Corner normals are rotated and quantized again (as a baking writer would).
    pub fn expand(&self) -> Flat {
        let (mut v, mut t, mut nc, mut ep, mut ee) = (vec![], vec![], vec![], vec![], vec![]);
        for i in &self.insts {
            let p = &self.parts[i.part as usize];
            let v0 = (v.len() / 3) as u32;
            for q in p.v.chunks(3) { v.extend((0..3).map(|a| i.m[3 * a] * q[0] + i.m[3 * a + 1] * q[1] + i.m[3 * a + 2] * q[2] + i.t[a])); }
            t.extend(p.t.iter().map(|x| x + v0));
            for q in p.nc.chunks(3) {
                let n = [q[0] as f64 / 32767.0, q[1] as f64 / 32767.0, q[2] as f64 / 32767.0];
                let r: Vec<f64> = (0..3).map(|a| (i.m[3 * a] * n[0] + i.m[3 * a + 1] * n[1] + i.m[3 * a + 2] * n[2]) / i.s).collect();
                let l = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
                nc.extend(r.iter().map(|x| (x / l * 32767.0).round() as i16));
            }
            let p0 = (ep.len() / 3) as u32;
            for q in p.ep.chunks(3) { ep.extend((0..3).map(|a| (i.m[3 * a] * q[0] as f64 + i.m[3 * a + 1] * q[1] as f64 + i.m[3 * a + 2] * q[2] as f64 + i.t[a]) as f32)); }
            for w in p.ew.chunks(EW) { ee.extend([w[0] + p0, w[1], w[2], w[3], 0, 0, 0, 0]); }
        }
        edge_bounds(&ep, &mut ee);
        let n = normals(&v, &t);
        let (nv, nt) = (v.len() / 3, t.len() / 3);
        Flat { nv, nt, v, t, n, c: vec![0.7f32; 3 * nt], nc, ep, ee, ef: vec![], tf: vec![], level: self.level, levels: self.levels }
    }

    /// the borrowed scene the renderer bins
    pub fn work(&self) -> Scene<'_> {
        let mut off = 0;
        let parts = self.parts.iter().map(|p| {
            let part = Part { mesh: Mesh { v: &p.v, t: &p.t, n: &p.n, c: &[], nc: &p.nc }, face: &p.face, cl: &p.cl, bound: part_bound(&p.v, &p.ep), edges: Edges { p: &p.ep, e: &p.ew }, ef: &p.ef, cache: off };
            off += p.v.len() / 3 + 1;
            part
        }).collect();
        Scene { k: self, parts, cache_len: off, assign: RwLock::new(HashMap::new()) }
    }
}

pub struct Scene<'a> { k: &'a Kins, parts: Vec<Part<'a>>, cache_len: usize, assign: RwLock<HashMap<usize, Vec<Vec<u32>>>> }

impl Scene<'_> {
    pub fn instances(&self) -> usize { self.k.insts.len() }
    pub fn parts(&self) -> usize { self.parts.len() }
    pub fn levels(&self) -> (usize, usize) { (self.k.level, self.k.levels) }
    /// the cost of drawing an instance: its triangles and edge segments
    fn cost(&self, i: &Inst) -> usize { let p = &self.k.parts[i.part as usize]; p.t.len() / 3 + p.ew.chunks(EW).map(|w| w[1] as usize).sum::<usize>() }
    /// the instances dealt to `k` chunks: heaviest first, each to the chunk with the least so far; ascending within a chunk
    fn deal(&self, k: usize) -> Vec<Vec<u32>> {
        let mut order: Vec<usize> = (0..self.k.insts.len()).collect();
        order.sort_by_key(|&i| (std::cmp::Reverse(self.cost(&self.k.insts[i])), i));
        let (mut lists, mut load) = (vec![vec![]; k], vec![0usize; k]);
        for i in order {
            let c = (0..k).min_by_key(|&c| (load[c], c)).unwrap();
            load[c] += self.cost(&self.k.insts[i]);
            lists[c].push(i as u32);
        }
        for l in &mut lists { l.sort_unstable(); }
        lists
    }
}

impl Work for Scene<'_> {
    fn triangles(&self) -> usize { self.k.insts.iter().map(|i| self.k.parts[i.part as usize].t.len() / 3).sum() }
    fn segments(&self) -> usize { self.k.insts.iter().map(|i| self.k.parts[i.part as usize].ew.chunks(EW).map(|w| w[1] as usize).sum::<usize>()).sum() }
    fn caps(&self, k: usize) -> Vec<Caps> {
        let lists = self.deal(k);
        let caps = lists.iter().map(|l| {
            let nt: usize = l.iter().map(|&i| self.k.parts[self.k.insts[i as usize].part as usize].t.len() / 3).sum();
            let ns: usize = l.iter().map(|&i| self.k.parts[self.k.insts[i as usize].part as usize].ew.chunks(EW).map(|w| w[1] as usize).sum::<usize>()).sum();
            Caps { rec: RECS_PER_TRI * nt, seg: ns + 64, vc: self.cache_len }
        }).collect();
        self.assign.write().unwrap().insert(k, lists);
        caps
    }
    fn bin(&self, k: usize, i: usize, cam: &Cam, c: &mut Ch) -> (f64, f64) {
        let a = self.assign.read().unwrap();
        let mine = &a[&k][i];
        let t1 = super::cpu();
        let Ch { rec, start, list, need, seg, sstart, slist, sneed, vc, .. } = c;
        let mut bi = Bins { rec, start, list, need, seg, sstart, slist, sneed };
        bin_scene(&self.parts, &self.k.insts, mine, vc, &self.k.pal, cam, &mut bi);
        // everything is binned together: the time is the triangles' and the edges' is 0
        (super::cpu() - t1, 0.0)
    }
}
