//! A CGM IR as triangles for the viewer: the shown shells tessellated at 1e-3 of the solids' diagonal (the density `cgm` uses, the
//! one the mesh hashes are made at; the density is chosen under T2.7), grouped by face.
use crate::cgm::Model;
use crate::cgm_mesh::{edge_bbox, shown_shells, tessellate_with};
use brep::tess::{Density, SAG_REL};

/// the density the viewer meshes B-rep parts at unless asked otherwise: `SAG_REL` of the diagonal, the edges at the faces' tolerance (what
/// the CGM mesh hashes are made at; the STEP mesher's `Density::default()` draws edges at 0.1 of it). Chosen under T2.7 (U3).
pub const DENSITY: Density = Density { sag_rel: SAG_REL, edge_ratio: 1.0 };

/// positions (f32 xyz), triangles (3 indices), and the number of triangles of each face in order (the triangles are sorted by face)
#[derive(Debug, Default)]
pub struct Geometry { pub pos: Vec<f32>, pub tri: Vec<u32>, pub face_tris: Vec<u32>, pub failed: usize }

/// the shown shells of an IR tessellated: the mesh and its sag
fn tessellated(ir: &[u8], d: Density, workers: usize) -> Result<(crate::cgm_mesh::Mesh, f64), String> {
    let m = Model::read(ir)?;
    let solids: Vec<usize> = (0..m.shells.len()).filter(|&i| m.shells[i].solid).collect();
    let size = |shells: &[usize]| { let b = edge_bbox(&m, shells); ((b[3] - b[0]).powi(2) + (b[4] - b[1]).powi(2) + (b[5] - b[2]).powi(2)).sqrt() };
    // the tolerance is relative to the solids' size; a part of surfaces only (no solids) takes the size of its shells
    let all: Vec<usize> = (0..m.shells.len()).collect();
    let diag = if solids.is_empty() { size(&all) } else { size(&solids) };
    let sag = d.sag_rel * if diag.is_finite() && diag > 0.0 { diag } else { 1.0 };
    let tessellate = |m: &Model, sag: f64, shells: &[usize], workers: usize| tessellate_with(m, sag, d.edge_ratio, shells, workers);
    // the solids the part shows; a part of surfaces only shows its sheets, then all its shells
    let mut mesh = tessellate(&m, sag, &shown_shells(&m, false), workers);
    if mesh.tris.is_empty() { mesh = tessellate(&m, sag, &shown_shells(&m, true), workers); }
    // a part whose bodies are not listed as shown (surfaces only): every shell it has
    if mesh.tris.is_empty() { mesh = tessellate(&m, sag, &all, workers); }
    Ok((mesh, sag))
}

/// IR bytes -> the geometry the viewer draws for a part that has no stored tessellation
pub fn geometry(ir: &[u8], workers: usize) -> Result<Geometry, String> { geometry_with(ir, DENSITY, workers) }

/// `geometry` at the given density. `geometry` uses `DENSITY`
pub fn geometry_with(ir: &[u8], d: Density, workers: usize) -> Result<Geometry, String> {
    let (mesh, _) = tessellated(ir, d, workers)?;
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

// ---- the merged display file: stored triangles (one part) and B-rep parts (each with levels, normals, edges) ----

use brep::geom::V;
use meshio::kins2::{self, Part, PartLevel, Placement, Scene};

/// the baked triangles of the parts a scene stores (cadcore's world-space part)
pub struct Stored { pub pos: Vec<f32>, pub tri: Vec<u32>, pub face: Vec<u32>, pub faces: u32 }
/// a part shown from its exact B-rep: the IR, its node's world matrix (column-major, as cadcore's `Matrix4`) and the loss warning to
/// keep when it cannot be meshed
pub struct Brep { pub ir: Vec<u8>, pub world: [f64; 16], pub warning: String }
/// the file, and per B-rep part its triangle and face counts (0, 0 when it could not be meshed)
pub struct Merged { pub bytes: Vec<u8>, pub counts: Vec<(u32, u32)> }

/// detail levels coarser than the full mesh: tolerances from a quarter of the chord, doubling (as `cgm --out`)
pub const LEVELS: usize = 10;
/// A part with fewer triangles than this gets no coarser levels of its own (its levels are the full mesh, stored once): on the corpus of
/// B-rep-only parts the parts above it hold two thirds of the triangles and need three quarters of the level time and size.
pub const LEVEL_MIN_TRIANGLES: usize = 1000;

fn part_of(m: &brep::tess::Mesh, chord: f64, nlev: usize, normals: bool, workers: usize) -> (Part, Vec<f64>) {
    let tols: Vec<f64> = (0..nlev).map(|k| 0.25 * chord * (1u64 << k) as f64).collect();
    // a small part: its levels are the full mesh again (empty levels, which the writer points at level 0)
    if m.tri.len() < LEVEL_MIN_TRIANGLES {
        let mut levels = vec![PartLevel { pos: m.pos.clone(), tri: m.tri.clone(), face: m.face.clone(), nrm: m.nrm.clone() }];
        levels.extend((0..nlev).map(|_| PartLevel::default()));
        return (Part { levels, edges: m.edges.clone() }, vec![0.0; nlev + 1]);
    }
    let lv = if nlev == 0 { vec![] } else { brep::simplify::levels_each(&m.pos, &m.tri, &m.face, &tols, workers) };
    let mut levels = vec![PartLevel { pos: m.pos.clone(), tri: m.tri.clone(), face: m.face.clone(), nrm: m.nrm.clone() }];
    let mut errs = vec![0.0];
    for l in &lv {
        let nrm = if normals { brep::mesh_attr::transfer_normals(m, &l.pos, &l.tri, &l.tag, workers) } else { vec![] };
        errs.push(l.err);
        levels.push(kins2::level_of(l, &nrm).1);
    }
    (Part { levels, edges: m.edges.clone() }, errs)
}

/// the part moved into world space (a placement the format cannot carry: a mirror or a non-uniform scale)
fn baked(mut p: Part, w: &[f64; 16], rotate_normals: bool) -> Part {
    let at = |q: &V| { let mut o = [0.0; 3]; for r in 0..3 { o[r] = w[r] * q[0] + w[4 + r] * q[1] + w[8 + r] * q[2] + w[12 + r]; } o };
    let det = w[0] * (w[5] * w[10] - w[9] * w[6]) - w[4] * (w[1] * w[10] - w[9] * w[2]) + w[8] * (w[1] * w[6] - w[5] * w[2]);
    let sc = |c: usize| (w[4 * c] * w[4 * c] + w[4 * c + 1] * w[4 * c + 1] + w[4 * c + 2] * w[4 * c + 2]).sqrt();
    let uniform = (sc(0) - sc(1)).abs() < 1e-9 * sc(0).max(1e-300) && (sc(0) - sc(2)).abs() < 1e-9 * sc(0).max(1e-300);
    for l in &mut p.levels {
        for q in &mut l.pos { *q = at(q); }
        if det < 0.0 { for t in &mut l.tri { t.swap(1, 2); } }
        if rotate_normals && uniform && !l.nrm.is_empty() {
            let s = sc(0);
            for c in &mut l.nrm {
                for n in c.iter_mut() {
                    let v = [n[0] as f64, n[1] as f64, n[2] as f64];
                    *n = [0, 1, 2].map(|r| ((w[r] * v[0] + w[4 + r] * v[1] + w[8 + r] * v[2]) / s) as f32);
                }
                if det < 0.0 { c.swap(1, 2); }
            }
        } else { l.nrm.clear(); }
    }
    for e in &mut p.edges { for q in &mut e.pts { *q = at(q); } }
    p
}

/// Builds the one display file of a scene whose parts come from two sources: `stored` (cadcore's baked triangles, a part at the
/// identity with levels but no normals, none when absent) and the B-rep parts (levels, per-vertex normals, edges, each placed by
/// its node's matrix). `levels` is the number of coarser detail levels (0: the full mesh only). The error of a level is the largest
/// over the parts (in world units). In `tree` the tokens `@T{k}@ @N{k}@ @F{k}@ @M{k}@` (first triangle, triangle count, first face,
/// face count of B-rep part k) are replaced by their numbers, and `@WARN@` (after existing warnings) / `@WARN0@` (alone) by the
/// warnings of the B-rep parts that could not be meshed.
pub fn merge(stored: Option<Stored>, breps: &[Brep], tree: &str, levels: usize, d: Density, workers: usize) -> Merged {
    let mut parts: Vec<Part> = vec![];
    let mut insts: Vec<Placement> = vec![];
    let mut errs_by_part: Vec<(Vec<f64>, f64)> = vec![];   // (errors of the levels in world units, scale)
    let (mut chord, mut face_next, mut tri_next) = (0f64, 0u32, 0u32);
    let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    if let Some(s) = &stored {
        if !s.tri.is_empty() {
            let m = brep::tess::Mesh {
                pos: s.pos.chunks(3).map(|c| [c[0] as f64, c[1] as f64, c[2] as f64]).collect(),
                tri: s.tri.chunks(3).map(|c| [c[0], c[1], c[2]]).collect(),
                face: s.face.clone(), nrm: vec![], edges: vec![],
            };
            let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
            for p in &m.pos { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
            let diag = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt();
            let c = 1e-3 * if diag.is_finite() && diag > 0.0 { diag } else { 1.0 };
            let (part, errs) = part_of(&m, c, levels, false, workers);
            chord = chord.max(c);
            parts.push(part);
            insts.push(Placement { part: 0, face0: 0, m: id, t: [0.0; 3] });
            errs_by_part.push((errs, 1.0));
            face_next = s.faces.max(s.face.iter().map(|&f| f + 1).max().unwrap_or(0));
            tri_next = m.tri.len() as u32;
        }
    }
    let mut counts = vec![];
    let (mut text, mut fails) = (tree.to_string(), vec![]);
    for (k, b) in breps.iter().enumerate() {
        let meshed = tessellated(&b.ir, d, workers).ok().filter(|(m, _)| !m.tris.is_empty());
        let Some((cm, sag)) = meshed else { counts.push((0, 0)); fails.push(b.warning.clone()); fill(&mut text, k, 0, 0, face_next, 0); continue };
        let m = cm.into_tess();
        let nf = m.face.iter().map(|&f| f + 1).max().unwrap_or(0);
        let (mut part, mut errs) = part_of(&m, sag, levels, true, workers);
        let w = &b.world;
        let col = |c: usize| (w[4 * c] * w[4 * c] + w[4 * c + 1] * w[4 * c + 1] + w[4 * c + 2] * w[4 * c + 2]).sqrt();
        let s = col(0);
        let det = w[0] * (w[5] * w[10] - w[9] * w[6]) - w[4] * (w[1] * w[10] - w[9] * w[2]) + w[8] * (w[1] * w[6] - w[5] * w[2]);
        let dot = |a: usize, c: usize| w[4 * a] * w[4 * c] + w[4 * a + 1] * w[4 * c + 1] + w[4 * a + 2] * w[4 * c + 2];
        let rigid = s > 0.0 && det > 0.0 && (col(1) - s).abs() < 1e-9 * s && (col(2) - s).abs() < 1e-9 * s && dot(0, 1).abs() < 1e-9 * s * s && dot(0, 2).abs() < 1e-9 * s * s && dot(1, 2).abs() < 1e-9 * s * s;
        let pl = if rigid {
            Placement { part: parts.len() as u32, face0: face_next, m: [0, 1, 2].map(|r| [w[r], w[4 + r], w[8 + r]]), t: [w[12], w[13], w[14]] }
        } else {
            let smax = (0..3).map(col).fold(0.0, f64::max);
            part = baked(part, w, true);
            for e in &mut errs { *e *= smax; }
            Placement { part: parts.len() as u32, face0: face_next, m: id, t: [0.0; 3] }
        };
        let scale = if rigid { s } else { 1.0 };
        chord = chord.max(sag * if rigid { s } else { (0..3).map(col).fold(0.0, f64::max) });
        counts.push((m.tri.len() as u32, nf));
        fill(&mut text, k, tri_next, m.tri.len() as u32, face_next, nf);
        tri_next += m.tri.len() as u32;
        face_next += nf;
        parts.push(part);
        insts.push(pl);
        errs_by_part.push((errs, scale));
    }
    // warnings of the parts that could not be shown
    let quoted: Vec<String> = fails.iter().map(|w| format!("\"{}\"", w.replace('\\', "\\\\").replace('"', "\\\""))).collect();
    text = text.replace("@WARN0@", &quoted.join(","));
    text = text.replace("@WARN@", &quoted.iter().map(|q| format!(",{q}")).collect::<String>());
    let nl = parts.iter().map(|p| p.levels.len()).max().unwrap_or(1);
    for p in &mut parts { while p.levels.len() < nl { p.levels.push(PartLevel::default()); } }   // (empty: the full mesh again)
    let errs: Vec<f64> = (0..nl).map(|k| errs_by_part.iter().map(|(e, s)| e.get(k).or(e.last()).copied().unwrap_or(0.0) * s).fold(0.0, f64::max)).collect();
    let scene = Scene { chord, errs, parts, insts, faces: face_next, tree: text, colors: vec![] };
    Merged { bytes: kins2::bytes(&scene), counts }
}

/// the numbers of B-rep part `k` in the tree
fn fill(text: &mut String, k: usize, t0: u32, nt: u32, f0: u32, nf: u32) {
    for (tag, v) in [("T", t0), ("N", nt), ("F", f0), ("M", nf)] { *text = text.replace(&format!("@{tag}{k}@"), &v.to_string()); }
}
