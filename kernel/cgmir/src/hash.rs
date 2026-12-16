//! Hash of the tessellated mesh of a CGM IR (native and WASM must agree).
use brep::hash::H;

/// CGM IR bytes -> displayed shells (cgm_mesh::displayed_shells) tessellated at 1e-3 of the solids' diagonal: (hash of points, triangles, faces and failures; triangle count)
pub fn cgm_mesh_hash(ir: &[u8], workers: usize) -> Option<(u64, usize)> {
    // the shells the viewer displays at the viewer's density (view::tessellated)
    let (mesh, _) = crate::view::tessellated(ir, crate::view::DENSITY, workers).ok()?;
    let mut h = H(0xcbf29ce484222325);
    h.u(mesh.p.len() as u64); mesh.p.iter().for_each(|p| p.iter().for_each(|&x| h.f(x)));
    h.u(mesh.tris.len() as u64); mesh.tris.iter().for_each(|t| t.iter().for_each(|&i| h.u(i as u64)));
    mesh.tri_face.iter().for_each(|&f| h.u(f as u64));
    mesh.faces.iter().for_each(|f| { [f.0 as u64, f.1 as u64, f.2 as u64, f.3 as u64, f.4 as u64].iter().for_each(|&x| h.u(x)); });
    mesh.failed.iter().for_each(|(i, why)| { h.u(*i as u64); why.bytes().for_each(|c| h.u(c as u64)); });
    mesh.edge_pts.iter().for_each(|(e, pts)| { h.u(*e as u64); pts.iter().for_each(|&i| h.u(i as u64)); });
    Some((h.0, mesh.tris.len()))
}
