//! A CGM IR as triangles for the viewer: the shown shells tessellated at 1e-3 of the solids' diagonal (the density `cgm` uses, the
//! one the mesh hashes are made at; the density is chosen under T2.7), grouped by face.
use crate::cgm::Model;
use crate::cgm_mesh::{edge_bbox, shown_shells, tessellate};

/// positions (f32 xyz), triangles (3 indices), and the number of triangles of each face in order (the triangles are sorted by face)
#[derive(Debug, Default)]
pub struct Geometry { pub pos: Vec<f32>, pub tri: Vec<u32>, pub face_tris: Vec<u32>, pub failed: usize }

/// IR bytes -> the geometry the viewer draws for a part that has no stored tessellation
pub fn geometry(ir: &[u8], workers: usize) -> Result<Geometry, String> {
    let m = Model::read(ir)?;
    let solids: Vec<usize> = (0..m.shells.len()).filter(|&i| m.shells[i].solid).collect();
    let size = |shells: &[usize]| { let b = edge_bbox(&m, shells); ((b[3] - b[0]).powi(2) + (b[4] - b[1]).powi(2) + (b[5] - b[2]).powi(2)).sqrt() };
    // the tolerance is relative to the solids' size; a part of surfaces only (no solids) takes the size of its shells
    let all: Vec<usize> = (0..m.shells.len()).collect();
    let diag = if solids.is_empty() { size(&all) } else { size(&solids) };
    let sag = 1e-3 * if diag.is_finite() && diag > 0.0 { diag } else { 1.0 };
    // the solids the part shows; a part of surfaces only shows its sheets, then all its shells
    let mut mesh = tessellate(&m, sag, &shown_shells(&m, false), workers);
    if mesh.tris.is_empty() { mesh = tessellate(&m, sag, &shown_shells(&m, true), workers); }
    // a part whose bodies are not listed as shown (surfaces only): every shell it has
    if mesh.tris.is_empty() { mesh = tessellate(&m, sag, &all, workers); }
    let failed = mesh.failed.len();
    let mut order: Vec<usize> = (0..mesh.tris.len()).collect();
    order.sort_by_key(|&t| mesh.tri_face[t]);   // stable: the face groups are contiguous, the order inside a face is kept
    let (mut tri, mut face_tris, mut last) = (Vec::with_capacity(3 * order.len()), vec![], u32::MAX);
    for &t in &order {
        if mesh.tri_face[t] != last { last = mesh.tri_face[t]; face_tris.push(0); }
        *face_tris.last_mut().unwrap() += 1;
        tri.extend(mesh.tris[t]);
    }
    let pos = mesh.p.iter().flat_map(|p| p.map(|x| x as f32)).collect();
    Ok(Geometry { pos, tri, face_tris, failed })
}
