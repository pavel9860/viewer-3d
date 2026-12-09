//! The instanced mesh file ("KINS"), for assemblies in which parts repeat: every distinct part is stored once, and the
//! file lists the instances (a placement and a face base each), so a viewer draws the placed model without a triangle
//! column that holds every instance. Little-endian:
//!
//! ```text
//! "KINS", u32 version (1)
//! u32 parts, u32 instances, u32 levels (>= 1, level 0 is the full mesh), u32 faces (over all instances), f32 chord
//! f64 lo[3], f64 hi[3]       the box of the placed full mesh (the viewer centres and scales by it)
//! per level: f32 error (deviation from the full mesh; 0 for level 0), then per part a block:
//!     u32 vertex count, u32 triangle count, f32 xyz per vertex, u32 x3 per triangle, u32 face id per triangle
//!     (part-local: the instance's `face0` is added)
//! sections, each a 4-byte tag, u32 payload byte length and the payload, in any order (a reader skips what it does not know):
//!   "INST": per instance u32 part, u32 face0, f64 m[9] (rows), f64 t[3]: world = m p + t; m is a rotation times a uniform
//!           scale with positive determinant (a mirrored instance is a part of its own)
//!   "NRML": the unit surface normal of every triangle corner as in `mesh_file`, i16 snorm x3, for each level, each part
//!   "EDGE": per part u32 point count, u32 edge count, f32 xyz per point, then per edge six u32 (as in `mesh_file`; the
//!           faces are part-local)
//!   "TREE": the instance tree JSON (`assembly::tree_json`); the triangle, edge and face ranges address the placed full
//!           mesh: the instances laid out one after the other, each as its part's level 0
//!   "COLR": the colour of every face (0xAABBGGRR, `mesh_file`), over the placed faces
//! ```
//! Positions of parts are in the model's units, the instances place them about the centre of the box. Level k of the
//! file is the part's k-th simplification in every part (each part has the same number of levels).

use crate::geom::V;
use crate::mesh_attr::{Corner, MeshEdge};

/// one detail level of one part
#[derive(Default, Clone)]
pub struct PartLevel { pub pos: Vec<V>, pub tri: Vec<[u32; 3]>, pub face: Vec<u32>, pub nrm: Vec<Corner> }

/// one distinct part: its levels (`levels[0]` the full mesh) and its edges
pub struct Part { pub levels: Vec<PartLevel>, pub edges: Vec<MeshEdge> }

/// where an instance of a part is: world = m p + t
#[derive(Clone, Copy)]
pub struct Placement { pub part: u32, pub face0: u32, pub m: [V; 3], pub t: V }

pub struct Scene {
    /// the chord of the full mesh and the error of each level (`errs[0]` = 0), in the part's units
    pub chord: f64,
    pub errs: Vec<f64>,
    pub parts: Vec<Part>,
    pub insts: Vec<Placement>,
    pub faces: u32,
    pub tree: String,
    pub colors: Vec<u32>,
}

impl Scene {
    /// the box of the placed full mesh (f32 positions as written, placed in f64)
    pub fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for i in &self.insts {
            for q in &self.parts[i.part as usize].levels[0].pos {
                let q = q.map(|x| x as f32 as f64);
                for k in 0..3 {
                    let p = i.m[k][0] * q[0] + i.m[k][1] * q[1] + i.m[k][2] * q[2] + i.t[k];
                    lo[k] = lo[k].min(p);
                    hi[k] = hi[k].max(p);
                }
            }
        }
        if lo[0] > hi[0] { ([0.0; 3], [0.0; 3]) } else { (lo, hi) }
    }

    /// triangles of the placed full mesh
    pub fn triangles(&self) -> usize { self.insts.iter().map(|i| self.parts[i.part as usize].levels[0].tri.len()).sum() }
}

fn block(b: &mut Vec<u8>, l: &PartLevel) {
    b.extend((l.pos.len() as u32).to_le_bytes());
    b.extend((l.tri.len() as u32).to_le_bytes());
    for p in &l.pos { for x in p { b.extend((*x as f32).to_le_bytes()); } }
    for t in &l.tri { for i in t { b.extend(i.to_le_bytes()); } }
    for f in &l.face { b.extend(f.to_le_bytes()); }
}

fn section(b: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    b.extend(tag);
    b.extend((payload.len() as u32).to_le_bytes());
    b.extend(payload);
}

/// the file's bytes
pub fn bytes(s: &Scene) -> Vec<u8> {
    let nl = s.errs.len();
    assert!(nl >= 1 && s.parts.iter().all(|p| p.levels.len() == nl), "every part needs the same levels");
    let mut b: Vec<u8> = b"KINS".to_vec();
    for x in [1, s.parts.len() as u32, s.insts.len() as u32, nl as u32, s.faces] { b.extend(x.to_le_bytes()); }
    b.extend((s.chord as f32).to_le_bytes());
    let (lo, hi) = s.bounds();
    for x in lo.iter().chain(&hi) { b.extend(x.to_le_bytes()); }
    for k in 0..nl {
        b.extend((s.errs[k] as f32).to_le_bytes());
        for p in &s.parts { block(&mut b, &p.levels[k]); }
    }
    let mut p = vec![];
    for i in &s.insts {
        p.extend(i.part.to_le_bytes());
        p.extend(i.face0.to_le_bytes());
        for x in i.m.iter().flatten().chain(&i.t) { p.extend(x.to_le_bytes()); }
    }
    section(&mut b, b"INST", &p);
    if s.parts.iter().all(|p| p.levels.iter().all(|l| l.nrm.len() == l.tri.len())) {
        let mut p = vec![];
        for k in 0..nl {
            for part in &s.parts { for c in &part.levels[k].nrm { for n in c { for x in n { p.extend(((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()); } } } }
        }
        section(&mut b, b"NRML", &p);
    }
    if s.parts.iter().any(|p| !p.edges.is_empty()) {
        let mut p = vec![];
        for part in &s.parts {
            p.extend(part.edges.iter().map(|e| e.pts.len() as u32).sum::<u32>().to_le_bytes());
            p.extend((part.edges.len() as u32).to_le_bytes());
            for q in part.edges.iter().flat_map(|e| &e.pts) { for x in q { p.extend((*x as f32).to_le_bytes()); } }
            let mut first = 0u32;
            for e in &part.edges {
                for x in [first, e.pts.len() as u32, e.kind as u32, e.faces[0], e.faces[1], e.id] { p.extend(x.to_le_bytes()); }
                first += e.pts.len() as u32;
            }
        }
        section(&mut b, b"EDGE", &p);
    }
    section(&mut b, b"TREE", s.tree.as_bytes());
    if s.colors.iter().any(|&x| x != 0) {
        let mut p: Vec<u8> = (s.colors.len() as u32).to_le_bytes().to_vec();
        for x in &s.colors { p.extend(x.to_le_bytes()); }
        section(&mut b, b"COLR", &p);
    }
    b
}

/// DIR/NAME and its entry in DIR/index.json
pub fn write(dir: &str, name: &str, s: &Scene) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(format!("{dir}/{name}"), bytes(s))?;
    crate::mesh_file::register(dir, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part() -> Part {
        let level = PartLevel { pos: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], tri: vec![[0, 1, 2]], face: vec![0], nrm: vec![] };
        Part { levels: vec![level], edges: vec![] }
    }

    #[test]
    fn header_sections_and_bounds() {
        let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let s = Scene {
            chord: 0.5, errs: vec![0.0], parts: vec![part()], faces: 2, tree: "{}".into(), colors: vec![],
            insts: vec![Placement { part: 0, face0: 0, m: id, t: [0.0; 3] }, Placement { part: 0, face0: 1, m: id, t: [10.0, 0.0, 0.0] }],
        };
        assert_eq!(s.triangles(), 2);
        let (lo, hi) = s.bounds();
        assert_eq!((lo[0], hi[0]), (0.0, 11.0));
        let b = bytes(&s);
        assert_eq!(&b[..4], b"KINS");
        let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!((u(4), u(8), u(12), u(16), u(20)), (1, 1, 2, 1, 2));
        let tag = |t: &[u8]| b.windows(4).any(|w| w == t);
        assert!(tag(b"INST") && tag(b"TREE") && !tag(b"EDGE") && !tag(b"COLR"));
    }
}
