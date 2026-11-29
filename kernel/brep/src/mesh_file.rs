//! The viewer's mesh file (`web/view.html`, `web/mesh.html`), little-endian:
//! a block = u32 vertex count, u32 triangle count, f32 xyz per vertex, u32 x3 per triangle, u32 face id per triangle;
//! the file = one block, then optionally "LODS", f32 chord (deviation of the mesh from the exact model), u32 level
//! count, and per level f32 error (measured deviation from the mesh) and a block. Lengths are multiplied by `scale`.
//! DIR/index.json lists the files of a directory.

/// one detail level: its error and its block
pub struct Level<'a> { pub err: f64, pub pos: &'a [[f64; 3]], pub tri: &'a [[u32; 3]], pub face: &'a [u32] }

fn block(b: &mut Vec<u8>, pos: &[[f64; 3]], tri: &[[u32; 3]], face: &[u32], scale: f64) {
    b.extend((pos.len() as u32).to_le_bytes());
    b.extend((tri.len() as u32).to_le_bytes());
    for p in pos { for x in p { b.extend(((x * scale) as f32).to_le_bytes()); } }
    for t in tri { for i in t { b.extend(i.to_le_bytes()); } }
    for f in face { b.extend(f.to_le_bytes()); }
}

/// Write DIR/NAME (the mesh, and its levels with their chord when `lods` is given) and add NAME to DIR/index.json.
pub fn write(dir: &str, name: &str, m: &crate::tess::Mesh, lods: Option<(f64, &[Level])>, scale: f64) -> std::io::Result<()> {
    let mut b: Vec<u8> = vec![];
    block(&mut b, &m.pos, &m.tri, &m.face, scale);
    if let Some((chord, lv)) = lods {
        b.extend(b"LODS");
        b.extend(((chord * scale) as f32).to_le_bytes());
        b.extend((lv.len() as u32).to_le_bytes());
        for l in lv { b.extend(((l.err * scale) as f32).to_le_bytes()); block(&mut b, l.pos, l.tri, l.face, scale); }
    }
    std::fs::create_dir_all(dir)?;
    std::fs::write(format!("{dir}/{name}"), b)?;
    let idx = format!("{dir}/index.json");
    let mut list: Vec<String> = std::fs::read_to_string(&idx).ok().map(|s| s.trim().trim_matches(|c| c == '[' || c == ']').split(',').map(|x| x.trim().trim_matches('"').to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    if !list.iter().any(|x| x == name) { list.push(name.to_string()); }
    list.sort();
    std::fs::write(idx, format!("[{}]", list.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(",")))
}
