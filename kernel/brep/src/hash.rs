//! 64-bit FNV hash of a Body: vertex coordinate bits, edge parameters and ends, curve and surface samples,
//! loop/coedge/face/shell structure and origins. Native and WASM imports of one file must agree.
use crate::topo::*;

struct H(u64);
impl H {
    fn u(&mut self, x: u64) { for b in x.to_le_bytes() { self.0 = (self.0 ^ b as u64).wrapping_mul(0x100000001b3); } }
    fn f(&mut self, x: f64) { self.u(x.to_bits()); }
}

pub fn body_hash(b: &Body, diag: f64, unsupported: &std::collections::HashMap<String, usize>) -> u64 {
    let mut h = H(0xcbf29ce484222325);
    h.f(b.tol); h.f(diag);
    for (_, v) in b.vertices.iter() { v.p.iter().for_each(|&x| h.f(x)); h.f(v.tol); }
    for (_, e) in b.edges.iter() {
        h.u(e.v[0].0 as u64); h.u(e.v[1].0 as u64); e.t.iter().for_each(|&x| h.f(x)); h.f(e.tol); h.u(e.origin.op as u64); h.u(e.origin.src as u64);
        match &e.curve {
            None => h.u(0),
            Some(c) => { h.u(1); let (a, z) = c.range(); h.f(a); h.f(z); for k in 0..=6 { let (p, d, _) = c.ev(a + (z - a) * k as f64 / 6.0); p.iter().chain(&d).for_each(|&x| h.f(x)); } h.u(c.periodic() as u64); }
        }
    }
    for (_, c) in b.coedges.iter() { h.u(c.edge.0 as u64); h.u(c.sense as u64); }
    for (_, l) in b.loops.iter() { h.u(l.coedges.len() as u64); l.coedges.iter().for_each(|c| h.u(c.0 as u64)); }
    for (_, f) in b.faces.iter() {
        h.u(f.sense as u64); h.f(f.tol); h.u(f.origin.op as u64); h.u(f.origin.src as u64);
        h.u(f.loops.len() as u64); f.loops.iter().for_each(|l| h.u(l.0 as u64));
        let d = f.surface.dom(); d.iter().for_each(|&x| h.f(x));
        for i in 0..=4 { for j in 0..=4 { let s = f.surface.ev(d[0] + (d[1] - d[0]) * i as f64 / 4.0, d[2] + (d[3] - d[2]) * j as f64 / 4.0); s.p.iter().chain(&s.u).chain(&s.v).for_each(|&x| h.f(x)); } }
    }
    for (_, s) in b.shells.iter() { h.u(s.closed as u64); h.u(s.faces.len() as u64); s.faces.iter().for_each(|f| h.u(f.0 as u64)); }
    let mut u: Vec<_> = unsupported.iter().collect();
    u.sort();
    for (k, n) in u { k.bytes().for_each(|c| h.u(c as u64)); h.u(*n as u64); }
    h.0
}


/// hash of a tessellated mesh: positions, triangles, face ids, corner normals and edge polylines (bit patterns)
pub fn mesh_hash(m: &crate::tess::Mesh) -> u64 {
    let mut h = H(0xcbf29ce484222325);
    h.u(m.pos.len() as u64); m.pos.iter().for_each(|p| p.iter().for_each(|&x| h.f(x)));
    h.u(m.tri.len() as u64); m.tri.iter().for_each(|t| t.iter().for_each(|&i| h.u(i as u64)));
    m.face.iter().for_each(|&f| h.u(f as u64));
    m.nrm.iter().for_each(|c| c.iter().for_each(|n| n.iter().for_each(|&x| h.u(x.to_bits() as u64))));
    for e in &m.edges { h.u(e.id as u64); h.u(e.kind as u64); e.faces.iter().for_each(|&f| h.u(f as u64)); e.pts.iter().for_each(|p| p.iter().for_each(|&x| h.f(x))); }
    h.0
}

/// import, sew, tessellate every face at chord 1e-3 of the diagonal: (mesh hash, triangle count), `None` when the import fails
pub fn step_mesh_hash(raw: &[u8], workers: usize) -> Option<(u64, usize)> {
    let mut im = crate::step::from_bytes(raw, workers).ok()?;
    let tol = im.body.tol;
    crate::sew::sew(&mut im.body, tol);
    let faces: Vec<_> = im.body.shells.iter().flat_map(|(_, s)| s.faces.iter().copied()).collect();
    let (m, _) = crate::tess::tessellate(&im.body, &faces, &crate::tess::Opts::default(), workers);
    Some((mesh_hash(&m), m.tri.len()))
}

/// CGM IR bytes -> shown shells tessellated at 1e-3 of the solids' diagonal: (hash of points, triangles, faces and failures; triangle count)
pub fn cgm_mesh_hash(ir: &[u8], workers: usize) -> Option<(u64, usize)> {
    use crate::cgm_mesh::{edge_bbox, shown_shells, tessellate};
    let m = crate::cgm::Model::read(ir).ok()?;
    let solids: Vec<usize> = (0..m.shells.len()).filter(|&i| m.shells[i].solid).collect();
    let b = edge_bbox(&m, &solids);
    let diag = ((b[3] - b[0]).powi(2) + (b[4] - b[1]).powi(2) + (b[5] - b[2]).powi(2)).sqrt();
    let sag = 1e-3 * if diag.is_finite() && diag > 0.0 { diag } else { 1.0 };
    let shells = shown_shells(&m, false);
    let mesh = tessellate(&m, sag, &shells, workers);
    let mut h = H(0xcbf29ce484222325);
    h.u(mesh.p.len() as u64); mesh.p.iter().for_each(|p| p.iter().for_each(|&x| h.f(x)));
    h.u(mesh.tris.len() as u64); mesh.tris.iter().for_each(|t| t.iter().for_each(|&i| h.u(i as u64)));
    mesh.tri_face.iter().for_each(|&f| h.u(f as u64));
    mesh.faces.iter().for_each(|f| { [f.0 as u64, f.1 as u64, f.2 as u64, f.3 as u64, f.4 as u64].iter().for_each(|&x| h.u(x)); });
    mesh.failed.iter().for_each(|(i, why)| { h.u(*i as u64); why.bytes().for_each(|c| h.u(c as u64)); });
    mesh.edge_pts.iter().for_each(|(e, pts)| { h.u(*e as u64); pts.iter().for_each(|&i| h.u(i as u64)); });
    Some((h.0, mesh.tris.len()))
}
