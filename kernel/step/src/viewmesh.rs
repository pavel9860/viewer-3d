//! The viewer's mesh file from a STEP file in memory: import, sew, tessellate, assemblies placed, detail levels with exact
//! corner normals, colours (what `brep mesh --out` writes). Used by the page (WASM) and checked byte for byte against the CLI.
use brep::topo::*;
use brep::{mesh_attr, simplify, tess};
use meshio::{mesh_file};
use crate::{step};

/// (mesh file bytes, one-line note)
pub fn from_step(raw: &[u8], chord: f64, edge_ratio: f64, workers: usize) -> Result<(Vec<u8>, String), String> {
    let mut im = step::from_bytes(raw, workers).map_err(|e| e.to_string())?;
    let tol = im.body.tol;
    brep::sew::sew(&mut im.body, tol);
    let b = &im.body;
    let faces: Vec<Id<Face>> = b.shells.iter().flat_map(|(_, sh)| sh.faces.iter().copied()).collect();
    let o = tess::Opts { chord, edge_ratio, ..Default::default() };
    let (mut all, _) = tess::tessellate(b, &faces, &o, workers);
    let mut diag = im.diag;
    let mut note = String::new();
    let mut tree: Option<String> = None;
    let mut placed_levels = None;
    let mut placed_colors: Option<Vec<u32>> = None;
    match crate::assembly::placed_mesh(raw, chord, edge_ratio, workers).map_err(|e| e.to_string()) {
        Ok(Some(p)) => {
            note = format!("assembly: {} instances of {} parts -> {} triangles", p.structure.instances.len(), p.parts, p.mesh.tri.len());
            diag = p.diag; tree = Some(p.tree); all = p.mesh; placed_levels = Some(p.levels); placed_colors = Some(p.colors);
        }
        Ok(None) => {}
        Err(e) => note = format!("assembly placement failed: {e}"),
    }
    let (mut lv, mut ln): (Vec<simplify::Level>, Vec<Vec<mesh_attr::Corner>>) = match placed_levels {
        Some(pl) => pl.into_iter().map(|l| (simplify::Level { pos: l.pos, tri: l.tri, tag: l.tag, err: l.err }, l.nrm)).unzip(),
        None => {
            let tols: Vec<f64> = (0..10).map(|k| 0.25 * chord * (1u64 << k) as f64).collect();
            let lv = simplify::levels(&all.pos, &all.tri, &all.face, &tols, workers);
            let ln = lv.iter().map(|l| {
                let fb = mesh_attr::transfer_normals(&all, &l.pos, &l.tri, &l.tag, workers);
                mesh_attr::exact_normals(b, &faces, &l.pos, &l.tri, &l.tag, 2.0 * (l.err + chord), &fb, workers).0
            }).collect();
            (lv, ln)
        }
    };
    let placed = placed_colors.is_some();
    let mut colors = placed_colors.unwrap_or_else(|| im.face_colors(&faces));
    let loose: Vec<&crate::tessellated::TriSet> = im.loose_tess().collect();
    if !placed && !loose.is_empty() {
        let base = colors.len() as u32;
        let with_nrm = all.nrm.len() == all.tri.len();
        crate::tessellated::append(&mut all.pos, &mut all.tri, &mut all.face, with_nrm.then_some(&mut all.nrm), base, &loose);
        for (l, n) in lv.iter_mut().zip(ln.iter_mut()) { crate::tessellated::append(&mut l.pos, &mut l.tri, &mut l.tag, Some(n), base, &loose); }
        colors.extend(loose.iter().map(|t| im.styles.leaf.get(&t.id).copied().unwrap_or(0)));
    }
    let levels: Vec<mesh_file::Level> = lv.iter().zip(&ln).map(|(l, n)| mesh_file::Level { err: l.err, pos: &l.pos, tri: &l.tri, face: &l.tag, nrm: n }).collect();
    let bytes = mesh_file::bytes_with(&all, Some((chord, &levels)), diag, tree.as_deref(), Some(&colors));
    Ok((bytes, format!("{} faces, {} triangles{}{}", b.faces.len(), all.tri.len(), if note.is_empty() { "" } else { " | " }, note)))
}
