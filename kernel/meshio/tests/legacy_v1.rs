//! The old display files, read for the one comparison that still needs them: `.mesh` (one block, optional LODS, NRML, EDGE, COLR,
//! TREE) and KINS v1 (parts and instances), as Scene. Not a product reader: the viewer opens KINS v2 only (`kins2_vs_v1.rs` checks
//! the new writer against old files when they are present; the `v1_to_v2` example converts a local corpus).
use brep::mesh_attr::{Corner, EdgeKind, MeshEdge};
use meshio::kins2::{Part, PartLevel, Placement, Scene};

struct R<'a>(&'a [u8]);
impl R<'_> {
    fn u(&self, o: usize) -> Result<u32, String> { self.0.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).ok_or_else(|| format!("v1 file too short at {o}")) }
    fn f(&self, o: usize) -> Result<f32, String> { self.u(o).map(f32::from_bits) }
    fn d(&self, o: usize) -> Result<f64, String> { self.0.get(o..o + 8).map(|x| f64::from_le_bytes(x.try_into().unwrap())).ok_or_else(|| "v1 file too short".to_string()) }
    fn i16(&self, o: usize) -> Result<i16, String> { self.0.get(o..o + 2).map(|x| i16::from_le_bytes([x[0], x[1]])).ok_or_else(|| "v1 file too short".to_string()) }
    /// a block: (level, offset after it)
    fn block(&self, o: usize) -> Result<(PartLevel, usize), String> {
        let (nv, nt) = (self.u(o)? as usize, self.u(o + 4)? as usize);
        let p = o + 8;
        let pos = (0..nv).map(|i| Ok([self.f(p + 12 * i)? as f64, self.f(p + 12 * i + 4)? as f64, self.f(p + 12 * i + 8)? as f64])).collect::<Result<Vec<_>, String>>()?;
        let t = p + 12 * nv;
        let tri = (0..nt).map(|i| Ok([self.u(t + 12 * i)?, self.u(t + 12 * i + 4)?, self.u(t + 12 * i + 8)?])).collect::<Result<Vec<_>, String>>()?;
        let f = t + 12 * nt;
        let face = (0..nt).map(|i| self.u(f + 4 * i)).collect::<Result<Vec<_>, String>>()?;
        Ok((PartLevel { pos, tri, face, nrm: vec![] }, f + 4 * nt))
    }
    fn corners(&self, o: usize, nt: usize) -> Result<Vec<Corner>, String> {
        (0..nt).map(|t| { let mut c = [[0f32; 3]; 3]; #[allow(clippy::needless_range_loop)] for k in 0..3 { #[allow(clippy::needless_range_loop)] for a in 0..3 { c[k][a] = self.i16(o + 18 * t + 6 * k + 2 * a)? as f32 / 32767.0; } } Ok(c) }).collect()
    }
    fn edges(&self, o: usize) -> Result<(Vec<MeshEdge>, usize), String> {
        let (np, ne) = (self.u(o)? as usize, self.u(o + 4)? as usize);
        let e0 = o + 8 + 12 * np;
        let mut es = vec![];
        for i in 0..ne {
            let w = |k: usize| self.u(e0 + 24 * i + 4 * k);
            let (first, n) = (w(0)? as usize, w(1)? as usize);
            let pts = (first..first + n).map(|j| Ok([self.f(o + 8 + 12 * j)? as f64, self.f(o + 8 + 12 * j + 4)? as f64, self.f(o + 8 + 12 * j + 8)? as f64])).collect::<Result<Vec<_>, String>>()?;
            let kind = match w(2)? { 0 => EdgeKind::Sharp, 1 => EdgeKind::Smooth, _ => EdgeKind::Boundary };
            es.push(MeshEdge { id: w(5)?, kind, faces: [w(3)?, w(4)?], pts });
        }
        Ok((es, e0 + 24 * ne))
    }
}

/// a v1 file as a scene (a `.mesh` is one part placed once at the identity)
pub fn read(b: &[u8]) -> Result<Scene, String> {
    let r = R(b);
    let kins = b.get(..4) == Some(b"KINS");
    let (mut parts, mut errs, mut insts, mut chord, mut faces): (Vec<Part>, Vec<f64>, Vec<Placement>, f64, u32);
    let mut off;
    let np;
    if kins {
        let (n, ni, nl) = (r.u(8)? as usize, r.u(12)? as usize, r.u(16)? as usize);
        np = n; faces = r.u(20)?; chord = r.f(24)? as f64;
        parts = (0..n).map(|_| Part { levels: vec![], edges: vec![] }).collect();
        errs = vec![];
        off = 76;
        for _ in 0..nl {
            errs.push(r.f(off)? as f64);
            off += 4;
            for p in parts.iter_mut() { let (l, e) = r.block(off)?; p.levels.push(l); off = e; }
        }
        insts = vec![];
        let _ = ni;
    } else {
        np = 1; faces = 0; insts = vec![Placement { part: 0, face0: 0, m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] }];
        let (l0, mut o) = r.block(0)?;
        parts = vec![Part { levels: vec![l0], edges: vec![] }]; errs = vec![0.0]; chord = 0.0;
        if b.get(o..o + 4) == Some(b"LODS") {
            chord = r.f(o + 4)? as f64;
            let n = r.u(o + 8)? as usize;
            o += 12;
            for _ in 0..n { errs.push(r.f(o)? as f64); let (l, e) = r.block(o + 4)?; parts[0].levels.push(l); o = e; }
        }
        off = o;
    }
    let (mut tree, mut colors) = (String::new(), vec![]);
    let mut nrml = None;
    let mut edge_at = None;
    let mut inst_at = None;
    while off + 8 <= b.len() {
        let (tag, len) = (&b[off..off + 4], r.u(off + 4)? as usize);
        let p = off + 8;
        match tag {
            b"NRML" => nrml = Some(p),
            b"EDGE" => edge_at = Some(p),
            b"INST" => inst_at = Some(p),
            b"TREE" => tree = String::from_utf8_lossy(&b[p..p + len]).into_owned(),
            b"COLR" => colors = (0..r.u(p)? as usize).map(|i| r.u(p + 4 + 4 * i)).collect::<Result<_, _>>()?,
            _ => {}
        }
        off = p + len;
    }
    if let Some(mut q) = nrml {
        for l in 0..errs.len() { for p in parts.iter_mut() { let nt = p.levels[l].tri.len(); p.levels[l].nrm = r.corners(q, nt)?; q += 18 * nt; } }
    }
    if let Some(mut o) = edge_at {
        for p in parts.iter_mut().take(np) { let (es, e) = r.edges(o)?; p.edges = es; o = e; }
    }
    if let Some(o) = inst_at {
        insts = (0..r.u(12)? as usize).map(|i| {
            let q = o + 104 * i;
            let m = [0, 1, 2].map(|a| [0, 1, 2].map(|c| r.d(q + 8 + 8 * (3 * a + c)).unwrap_or(0.0)));
            Ok(Placement { part: r.u(q)?, face0: r.u(q + 4)?, m, t: [r.d(q + 80)?, r.d(q + 88)?, r.d(q + 96)?] })
        }).collect::<Result<_, String>>()?;
    }
    if !kins { faces = (colors.len() as u32).max(parts[0].levels[0].face.iter().map(|&f| f + 1).max().unwrap_or(0)); }
    Ok(Scene { chord, errs, parts, insts, faces, tree, colors })
}
