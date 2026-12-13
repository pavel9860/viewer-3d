//! The viewer's mesh file (`web/view.html`, `web/mesh.html`), little-endian:
//! a block = u32 vertex count, u32 triangle count, f32 xyz per vertex, u32 x3 per triangle, u32 face id per triangle;
//! the file = one block, then optionally "LODS", f32 chord (deviation of the mesh from the exact model), u32 level
//! count, and per level f32 error (measured deviation from the mesh) and a block. Lengths are multiplied by `scale`.
//! After the LODS section (or the first block) come optional sections, each a 4-byte tag, u32 payload byte length and
//! the payload, so a reader skips what it does not know (a reader that stops after LODS ignores them):
//!   "NRML": the unit surface normal of every triangle corner (outward, from the surface at the vertex's (u, v), the
//!           face sense applied), i16 snorm x3 per corner, 3 corners per triangle in triangle order: the full mesh
//!           first, then each level in file order;
//!   "EDGE": the B-rep edges as polylines tessellated to the edge chord: u32 point count, u32 edge count, f32 xyz per
//!           point, then per edge six u32: first point, number of points, kind (0 sharp, 1 smooth (the faces' normals
//!           agree within 1 degree), 2 boundary (one face)), face a, face b (u32::MAX: none; the ids of the face
//!           column), the B-rep edge id. An edge's points are contiguous and run along the edge. Seam edges (the same
//!           face on both sides) and degenerate edges are not written;
//!   "COLR": surface colours: u32 count N (the face ids of the first block, including the faces added for AP242
//!           triangulated sets), then N u32 per face, 0xAABBGGRR; alpha 0 means no colour was given (the viewer's
//!           default applies), otherwise alpha is the opacity (255 opaque). A face's own colour wins over its solid's;
//!           an assembly instance's colour overrides its faces';
//!   "TREE": UTF-8 JSON, the product and instance tree (see `assembly::tree_json`): {format, warnings, nodes: {name,
//!           inst, kids}, instances: [{name, tri: [first, count], edge: [first, count], face: [first, count]}]}; the
//!           ranges address the triangle, edge and face columns of the first block and the EDGE section.
//! DIR/index.json lists the files of a directory.

use crate::mesh_attr::Corner;

/// one detail level: its error and its block
pub struct Level<'a> { pub err: f64, pub pos: &'a [[f64; 3]], pub tri: &'a [[u32; 3]], pub face: &'a [u32], pub nrm: &'a [Corner] }

fn block(b: &mut Vec<u8>, pos: &[[f64; 3]], tri: &[[u32; 3]], face: &[u32], scale: f64) {
    b.extend((pos.len() as u32).to_le_bytes());
    b.extend((tri.len() as u32).to_le_bytes());
    for p in pos { for x in p { b.extend(((x * scale) as f32).to_le_bytes()); } }
    for t in tri { for i in t { b.extend(i.to_le_bytes()); } }
    for f in face { b.extend(f.to_le_bytes()); }
}

fn normals(b: &mut Vec<u8>, nrm: &[Corner]) {
    for c in nrm { for n in c { for x in n { b.extend(((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()); } } }
}

fn section(b: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    b.extend(tag);
    b.extend((payload.len() as u32).to_le_bytes());
    b.extend(payload);
}

fn edges(b: &mut Vec<u8>, edges: &[crate::mesh_attr::MeshEdge], scale: f64) {
    b.extend((edges.iter().map(|e| e.pts.len() as u32).sum::<u32>()).to_le_bytes());
    b.extend((edges.len() as u32).to_le_bytes());
    for p in edges.iter().flat_map(|e| &e.pts) { for x in p { b.extend(((x * scale) as f32).to_le_bytes()); } }
    let mut first = 0u32;
    for e in edges {
        for x in [first, e.pts.len() as u32, e.kind as u32, e.faces[0], e.faces[1], e.id] { b.extend(x.to_le_bytes()); }
        first += e.pts.len() as u32;
    }
}

/// Write DIR/NAME (the mesh, and its levels with their chord when `lods` is given) and add NAME to DIR/index.json.
pub fn write(dir: &str, name: &str, m: &crate::tess::Mesh, lods: Option<(f64, &[Level])>, scale: f64, tree: Option<&str>) -> std::io::Result<()> {
    write_with(dir, name, m, lods, scale, tree, None)
}

/// `write` with the face colours (the "COLR" section) when given
pub fn write_with(dir: &str, name: &str, m: &crate::tess::Mesh, lods: Option<(f64, &[Level])>, scale: f64, tree: Option<&str>, colors: Option<&[u32]>) -> std::io::Result<()> {
    let b = bytes_with(m, lods, scale, tree, colors);
    std::fs::create_dir_all(dir)?;
    std::fs::write(format!("{dir}/{name}"), b)?;
    register(dir, name)
}

/// the file's bytes (what `write_with` stores)
pub fn bytes_with(m: &crate::tess::Mesh, lods: Option<(f64, &[Level])>, scale: f64, tree: Option<&str>, colors: Option<&[u32]>) -> Vec<u8> {
    let mut b: Vec<u8> = vec![];
    block(&mut b, &m.pos, &m.tri, &m.face, scale);
    if let Some((chord, lv)) = lods {
        b.extend(b"LODS");
        b.extend(((chord * scale) as f32).to_le_bytes());
        b.extend((lv.len() as u32).to_le_bytes());
        for l in lv { b.extend(((l.err * scale) as f32).to_le_bytes()); block(&mut b, l.pos, l.tri, l.face, scale); }
    }
    if m.nrm.len() == m.tri.len() && lods.map_or(true, |(_, lv)| lv.iter().all(|l| l.nrm.len() == l.tri.len())) {
        let mut p = vec![];
        normals(&mut p, &m.nrm);
        for l in lods.map_or(&[][..], |x| x.1) { normals(&mut p, l.nrm); }
        section(&mut b, b"NRML", &p);
    }
    if !m.edges.is_empty() {
        let mut p = vec![];
        edges(&mut p, &m.edges, scale);
        section(&mut b, b"EDGE", &p);
    }
    if let Some(t) = tree { section(&mut b, b"TREE", t.as_bytes()); }
    if let Some(c) = colors.filter(|c| c.iter().any(|&x| x != 0)) {
        let mut p: Vec<u8> = (c.len() as u32).to_le_bytes().to_vec();
        for x in c { p.extend(x.to_le_bytes()); }
        section(&mut b, b"COLR", &p);
    }
    b
}

/// add NAME to DIR/index.json (sorted, once)
pub fn register(dir: &str, name: &str) -> std::io::Result<()> {
    let idx = format!("{dir}/index.json");
    let mut list: Vec<String> = std::fs::read_to_string(&idx).ok().map(|s| s.trim().trim_matches(|c| c == '[' || c == ']').split(',').map(|x| x.trim().trim_matches('"').to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    if !list.iter().any(|x| x == name) { list.push(name.to_string()); }
    list.sort();
    std::fs::write(idx, format!("[{}]", list.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(",")))
}
