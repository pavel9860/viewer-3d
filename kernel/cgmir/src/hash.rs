//! Hash of the tessellated mesh of a CGM IR (native and WASM must agree).
use brep::hash::H;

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
