//! Hash of the tessellated mesh of a STEP file (native and WASM imports must agree).
use brep::hash::mesh_hash;

/// import, sew, tessellate every face at chord 1e-3 of the diagonal: (mesh hash, triangle count), `None` when the import fails
pub fn step_mesh_hash(raw: &[u8], workers: usize) -> Option<(u64, usize)> {
    let mut im = crate::step::from_bytes(raw, workers).ok()?;
    let tol = im.body.tol;
    brep::sew::sew(&mut im.body, tol);
    let faces: Vec<_> = im.body.shells.iter().flat_map(|(_, s)| s.faces.iter().copied()).collect();
    let (m, _) = brep::tess::tessellate(&im.body, &faces, &brep::tess::Opts::default(), workers);
    Some((mesh_hash(&m), m.tri.len()))
}

