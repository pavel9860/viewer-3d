//! The viewer's display file, KINS v2 (`kernel/KINS2.md`): every distinct part once, per detail level a chunk with positions
//! quantized in the part's box, one octahedral normal per vertex (vertices split where the corner normals differ), a coded
//! index stream and face ids, the part's B-rep edges, the instances (a placement and a face base each), the instance tree
//! and the face colours. The C++ writer (`cadcore/src/core/kins2.cpp`) produces the same bytes for the same input
//! (`kernel/testdata/kins2`: shared vectors); the decoders are `kcore::kins2` (WASM and native) and `web/kins2.js`.
//!
//! The quantization is declared in `kcore::kins2` (`QUANT_BITS`, `NORMAL_BITS`, `NORMAL_SPLIT_DEG`) and stored in the file's header.
use brep::geom::V;
use brep::mesh_attr::{Corner, MeshEdge};
use kcore::kins2::{BLOCK, NORMAL_BITS, NORMAL_SPLIT_DEG, QUANT_BITS};

/// one detail level of one part (positions in the part's units; `nrm`: a normal per triangle corner, or empty)
#[derive(Default, Clone)]
pub struct PartLevel { pub pos: Vec<V>, pub tri: Vec<[u32; 3]>, pub face: Vec<u32>, pub nrm: Vec<Corner> }

/// one distinct part: its levels (`levels[0]` the full mesh) and its edges
pub struct Part { pub levels: Vec<PartLevel>, pub edges: Vec<MeshEdge> }

/// where an instance of a part is: world = m p + t (m a rotation times a uniform scale with positive determinant)
#[derive(Clone, Copy)]
pub struct Placement { pub part: u32, pub face0: u32, pub m: [V; 3], pub t: V }

pub struct Scene {
    /// the chord of the full mesh and the error of each level (`errs[0]` = 0), in the part's units
    pub chord: f64,
    pub errs: Vec<f64>,
    pub parts: Vec<Part>,
    pub insts: Vec<Placement>,
    pub faces: u32,
    pub tree: String,
    pub colors: Vec<u32>,
}

impl Scene {
    /// the box of the placed full mesh (f32 positions as written, placed in f64)
    pub fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for i in &self.insts {
            for q in &self.parts[i.part as usize].levels[0].pos {
                let q = q.map(|x| x as f32 as f64);
                for k in 0..3 {
                    let p = i.m[k][0] * q[0] + i.m[k][1] * q[1] + i.m[k][2] * q[2] + i.t[k];
                    lo[k] = lo[k].min(p);
                    hi[k] = hi[k].max(p);
                }
            }
        }
        if lo[0] > hi[0] { ([0.0; 3], [0.0; 3]) } else { (lo, hi) }
    }

    /// triangles of the placed full mesh
    pub fn triangles(&self) -> usize { self.insts.iter().map(|i| self.parts[i.part as usize].levels[0].tri.len()).sum() }

    /// A single body (or a baked assembly) as a scene: one part, one instance at the identity. `scale` multiplies lengths (the page's
    /// units); `levels` are the coarser levels `(error, level)`; `colors` one per face (empty: none).
    pub fn flat(m: &brep::tess::Mesh, chord: f64, levels: Vec<(f64, PartLevel)>, scale: f64, tree: Option<&str>, colors: &[u32]) -> Scene {
        let sc = |p: &V| [p[0] * scale, p[1] * scale, p[2] * scale];
        let mut errs = vec![0.0];
        let mut lv = vec![PartLevel { pos: m.pos.iter().map(sc).collect(), tri: m.tri.clone(), face: m.face.clone(), nrm: m.nrm.clone() }];
        for (e, mut l) in levels {
            errs.push(e * scale);
            for p in &mut l.pos { *p = sc(p); }
            lv.push(l);
        }
        let edges = m.edges.iter().map(|e| MeshEdge { id: e.id, kind: e.kind, faces: e.faces, pts: e.pts.iter().map(sc).collect() }).collect();
        let faces = (colors.len() as u32).max(m.face.iter().map(|&f| f + 1).max().unwrap_or(0));
        let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        Scene { chord: chord * scale, errs, parts: vec![Part { levels: lv, edges }], insts: vec![Placement { part: 0, face0: 0, m: id, t: [0.0; 3] }], faces, tree: tree.unwrap_or("").to_string(), colors: colors.to_vec() }
    }
}

/// a simplified level of a mesh as `Scene::flat` takes it: its error and its columns
pub fn level_of(l: &brep::simplify::Level, nrm: &[Corner]) -> (f64, PartLevel) {
    (l.err, PartLevel { pos: l.pos.clone(), tri: l.tri.clone(), face: l.tag.clone(), nrm: nrm.to_vec() })
}

// ---- byte writers ----
fn u32s(b: &mut Vec<u8>, xs: &[u32]) { for x in xs { b.extend(x.to_le_bytes()); } }
fn zig(d: i32) -> u32 { ((d << 1) ^ (d >> 31)) as u32 }
fn varint(b: &mut Vec<u8>, mut x: u32) { while x >= 0x80 { b.push((x & 0x7f) as u8 | 0x80); x >>= 7; } b.push(x as u8); }
fn round(x: f64) -> f64 { (x + 0.5).floor() }

/// `cols` interleaved u16 columns of `n` values: per column and block of `BLOCK` values the bit width and the bit-packed zigzag deltas
fn columns(out: &mut Vec<u8>, v: &[u16], n: usize, cols: usize) {
    for c in 0..cols {
        let mut prev = 0i32;
        let mut b = 0;
        while b < n {
            let m = BLOCK.min(n - b);
            let mut z = [0u32; BLOCK];
            let mut w = 0;
            for i in 0..m {
                let x = v[(b + i) * cols + c] as i32;
                z[i] = zig(x - prev);
                prev = x;
                w = w.max(32 - z[i].leading_zeros());
            }
            out.push(w as u8);
            let (mut acc, mut bits) = (0u64, 0u32);
            if w > 0 {
                for &zi in &z[..m] {
                    acc |= (zi as u64) << bits;
                    bits += w;
                    while bits >= 8 { out.push(acc as u8); acc >>= 8; bits -= 8; }
                }
                if bits > 0 { out.push(acc as u8); }
            }
            b += m;
        }
    }
}

fn oct(n: [f64; 3], nb: u32) -> [u16; 2] {
    let s = n[0].abs() + n[1].abs() + n[2].abs();
    let s = if s == 0.0 { 1.0 } else { s };
    let (mut u, mut v) = (n[0] / s, n[1] / s);
    if n[2] < 0.0 {
        let ou = u;
        u = (1.0 - v.abs()) * if ou >= 0.0 { 1.0 } else { -1.0 };
        v = (1.0 - ou.abs()) * if v >= 0.0 { 1.0 } else { -1.0 };
    }
    let m = ((1u32 << nb) - 1) as f64;
    [round((u * 0.5 + 0.5) * m) as u16, round((v * 0.5 + 0.5) * m) as u16]
}

fn quant(x: f64, lo: f64, hi: f64) -> u16 {
    let ext = hi - lo;
    if !(ext > 0.0) { return 0; }
    let qm = ((1u32 << QUANT_BITS) - 1) as f64;
    round((x - lo) / ext * qm).clamp(0.0, qm) as u16
}

type Box3 = ([f64; 3], [f64; 3]);

/// the chunk payload of one level: error, five stream lengths (positions, normals, indices, faces, source ids), the streams
fn chunk(l: &PartLevel, bx: &Box3, err: f64) -> (Vec<u8>, usize, usize) {
    let nt = l.tri.len();
    let has_n = l.nrm.len() == nt && nt > 0;
    let cos_split = (NORMAL_SPLIT_DEG * std::f64::consts::PI / 180.0).cos();
    // vertices split by corner-normal class, in order of first use
    let mut per: Vec<Vec<usize>> = vec![vec![]; l.pos.len()];
    let mut verts: Vec<(usize, [f64; 3])> = vec![];
    let mut idx = vec![0u32; 3 * nt];
    let mut order: Vec<u32> = vec![];
    let mut renum: Vec<i64> = vec![];
    for t in 0..nt {
        for k in 0..3 {
            let v = l.tri[t][k] as usize;
            let n = if has_n {
                let c = l.nrm[t][k];
                let (x, y, z) = (c[0] as f64, c[1] as f64, c[2] as f64);
                let len = (x * x + y * y + z * z).sqrt();
                let len = if len == 0.0 { 1.0 } else { len };
                [x / len, y / len, z / len]
            } else { [0.0; 3] };
            let mut found = usize::MAX;
            for &e in &per[v] {
                let q = verts[e].1;
                if !has_n || q[0] * n[0] + q[1] * n[1] + q[2] * n[2] >= cos_split { found = e; break; }
            }
            if found == usize::MAX { found = verts.len(); verts.push((v, n)); per[v].push(found); renum.push(-1); }
            if renum[found] < 0 { renum[found] = order.len() as i64; order.push(found as u32); }
            idx[3 * t + k] = renum[found] as u32;
        }
    }
    let nv = order.len();
    let mut pos = vec![0u16; 3 * nv];
    let mut nr = vec![0u16; if has_n { 2 * nv } else { 0 }];
    for (i, &e) in order.iter().enumerate() {
        let (v, n) = verts[e as usize];
        for k in 0..3 { pos[3 * i + k] = quant(l.pos[v][k] as f32 as f64, bx.0[k], bx.1[k]); }
        if has_n { let o = oct(n, NORMAL_BITS); nr[2 * i] = o[0]; nr[2 * i + 1] = o[1]; }
    }
    let (mut s0, mut s1, mut s2, mut s3) = (vec![], vec![], vec![], vec![]);
    columns(&mut s0, &pos, nv, 3);
    if has_n { columns(&mut s1, &nr, nv, 2); }
    let mut next = 0u32;
    for &i in &idx { if i == next { varint(&mut s2, 0); next += 1; } else { varint(&mut s2, next - i); } }
    let mut prev = 0i64;
    for &f in &l.face { varint(&mut s3, zig((f as i64 - prev) as i32)); prev = f as i64; }
    let mut out = vec![];
    out.extend((err as f32).to_le_bytes());
    u32s(&mut out, &[s0.len() as u32, s1.len() as u32, s2.len() as u32, s3.len() as u32, 0]);
    for s in [&s0, &s1, &s2, &s3] { out.extend(s); }
    (out, nv, nt)
}

fn edges_bytes(es: &[MeshEdge], bx: &Box3) -> Vec<u8> {
    let pts: Vec<&V> = es.iter().flat_map(|e| &e.pts).collect();
    let mut out = vec![];
    u32s(&mut out, &[pts.len() as u32, es.len() as u32]);
    let mut q = vec![0u16; 3 * pts.len()];
    for (i, p) in pts.iter().enumerate() { for k in 0..3 { q[3 * i + k] = quant(p[k] as f32 as f64, bx.0[k], bx.1[k]); } }
    columns(&mut out, &q, pts.len(), 3);
    // the first point of each edge follows from the counts; faces are stored plus one so that "none" (u32::MAX) is 0
    let cols: [Box<dyn Fn(&MeshEdge) -> u32>; 5] = [Box::new(|e| e.pts.len() as u32), Box::new(|e| e.kind as u32), Box::new(|e| e.faces[0].wrapping_add(1)), Box::new(|e| e.faces[1].wrapping_add(1)), Box::new(|e| e.id)];
    for c in &cols {
        let mut prev = 0u32;
        for e in es { let v = c(e); varint(&mut out, zig(v.wrapping_sub(prev) as i32)); prev = v; }
    }
    out
}

fn part_box(p: &Part) -> Box3 {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let mut grow = |q: &V| for k in 0..3 { let x = q[k] as f32 as f64; lo[k] = lo[k].min(x); hi[k] = hi[k].max(x); };
    for l in &p.levels { for q in &l.pos { grow(q); } }
    for e in &p.edges { for q in &e.pts { grow(q); } }
    if lo[0] > hi[0] { ([0.0; 3], [0.0; 3]) } else { (lo, hi) }
}

/// bytes of the header before the table: tag, version, parts, instances, levels, faces, quant bits, normal bits, chord, box, table length, body offset
pub const HEADER: usize = 92;
pub const ENTRY: usize = 32;

/// the file's bytes
pub fn bytes(s: &Scene) -> Vec<u8> {
    let nl = s.errs.len();
    assert!(nl >= 1 && s.parts.iter().all(|p| p.levels.len() == nl), "every part needs the same levels");
    struct E { tag: &'static [u8; 4], part: u32, level: u32, a: u32, b: u32, data: Vec<u8>, alias: Option<usize> }
    let mut es: Vec<E> = vec![];
    let boxes: Vec<Box3> = s.parts.iter().map(part_box).collect();
    for (i, bx) in boxes.iter().enumerate() {
        let mut d = vec![];
        for x in bx.0.iter().chain(&bx.1) { d.extend(x.to_le_bytes()); }
        es.push(E { tag: b"PBOX", part: i as u32, level: 0, a: 0, b: 0, data: d, alias: None });
    }
    for l in 0..nl {
        for (i, p) in s.parts.iter().enumerate() {
            // a level without triangles (the part has some) is the full mesh again: its table entry points at level 0's chunk
            if l > 0 && p.levels[l].tri.is_empty() && !p.levels[0].tri.is_empty() {
                let at = es.iter().position(|e| e.tag == b"CHNK" && e.part == i as u32 && e.level == 0).unwrap();
                es.push(E { tag: b"CHNK", part: i as u32, level: l as u32, a: es[at].a, b: es[at].b, data: vec![], alias: Some(at) });
                continue;
            }
            let (d, nv, nt) = chunk(&p.levels[l], &boxes[i], s.errs[l]);
            es.push(E { tag: b"CHNK", part: i as u32, level: l as u32, a: nv as u32, b: nt as u32, data: d, alias: None });
        }
    }
    for (i, p) in s.parts.iter().enumerate() {
        if !p.edges.is_empty() { es.push(E { tag: b"EDGE", part: i as u32, level: 0, a: 0, b: 0, data: edges_bytes(&p.edges, &boxes[i]), alias: None }); }
    }
    let mut d = vec![];
    for i in &s.insts {
        u32s(&mut d, &[i.part, i.face0]);
        for x in i.m.iter().flatten().chain(&i.t) { d.extend(x.to_le_bytes()); }
    }
    es.push(E { tag: b"INST", part: 0, level: 0, a: 0, b: 0, data: d, alias: None });
    if !s.tree.is_empty() { es.push(E { tag: b"TREE", part: 0, level: 0, a: 0, b: 0, data: s.tree.as_bytes().to_vec(), alias: None }); }
    if s.colors.iter().any(|&x| x != 0) {
        let mut d: Vec<u8> = (s.colors.len() as u32).to_le_bytes().to_vec();
        for x in &s.colors { d.extend(x.to_le_bytes()); }
        es.push(E { tag: b"COLR", part: 0, level: 0, a: 0, b: 0, data: d, alias: None });
    }
    let base = HEADER + ENTRY * es.len();
    let mut b: Vec<u8> = b"KIN2".to_vec();
    u32s(&mut b, &[2, s.parts.len() as u32, s.insts.len() as u32, nl as u32, s.faces, QUANT_BITS, NORMAL_BITS]);
    b.extend((s.chord as f32).to_le_bytes());
    let (lo, hi) = s.bounds();
    for x in lo.iter().chain(&hi) { b.extend(x.to_le_bytes()); }
    u32s(&mut b, &[es.len() as u32, base as u32]);
    let mut off = base;
    let mut at: Vec<(usize, usize)> = Vec::with_capacity(es.len());   // (offset, length) of each entry's bytes
    for e in &es {
        let (o, l) = match e.alias { Some(t) => at[t], None => (off, e.data.len()) };
        b.extend(e.tag);
        u32s(&mut b, &[e.part, e.level, o as u32, l as u32, e.a, e.b, 0]);
        at.push((o, l));
        if e.alias.is_none() { off += (e.data.len() + 3) & !3; }
    }
    for e in &es {
        b.extend(&e.data);
        while !b.len().is_multiple_of(4) { b.push(0); }
    }
    b
}

/// DIR/NAME and its entry in DIR/index.json
pub fn write(dir: &str, name: &str, s: &Scene) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(format!("{dir}/{name}"), bytes(s))?;
    register(dir, name)
}

/// add NAME to DIR/index.json (sorted, once)
pub fn register(dir: &str, name: &str) -> std::io::Result<()> {
    let idx = format!("{dir}/index.json");
    let mut list: Vec<String> = std::fs::read_to_string(&idx).ok().map(|s| s.trim().trim_matches(|c| c == '[' || c == ']').split(',').map(|x| x.trim().trim_matches('"').to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    if !list.iter().any(|x| x == name) { list.push(name.to_string()); }
    list.sort();
    std::fs::write(idx, format!("[{}]", list.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(",")))
}

/// one entry of the file's table
#[derive(Clone, Debug, PartialEq)]
pub struct Entry { pub tag: [u8; 4], pub part: u32, pub level: u32, pub at: usize, pub len: usize, pub a: u32, pub b: u32 }

/// the section table of a file
pub fn table(b: &[u8]) -> Result<Vec<Entry>, String> {
    let u = |o: usize| -> Result<u32, String> { b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).ok_or_else(|| "file too short".to_string()) };
    if b.get(..4) != Some(b"KIN2") { return Err("not a KIN2 file".into()); }
    (0..u(84)? as usize).map(|i| {
        let o = HEADER + ENTRY * i;
        Ok(Entry { tag: b.get(o..o + 4).ok_or("short table")?.try_into().unwrap(), part: u(o + 4)?, level: u(o + 8)?, at: u(o + 12)? as usize, len: u(o + 16)? as usize, a: u(o + 20)?, b: u(o + 24)? })
    }).collect()
}

/// a decoded part level: the columns of `kcore::kins2::decode_chunk`
pub struct Decoded { pub nv: usize, pub nt: usize, pub err: f32, pub pos: Vec<f32>, pub tri: Vec<u32>, pub face: Vec<u32>, pub nrm: Option<Vec<i16>> }
pub struct DecodedFile { pub parts: usize, pub insts: usize, pub levels: usize, pub faces: u32, pub qbits: u32, pub nbits: u32, pub chord: f32, pub lo: [f64; 3], pub hi: [f64; 3],
    pub boxes: Vec<Box3>, pub chunks: Vec<Vec<Decoded>>, pub edges: Vec<Option<(Vec<f32>, Vec<u32>)>>, pub inst: Vec<u8>, pub tree: String, pub colors: Vec<u32> }

/// every chunk of a file (tests and tools; the page reads chunks on demand through the table)
pub fn read(b: &[u8]) -> Result<DecodedFile, String> {
    let u = |o: usize| -> Result<u32, String> { b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).ok_or_else(|| "file too short".to_string()) };
    let d = |o: usize| -> Result<f64, String> { b.get(o..o + 8).map(|x| f64::from_le_bytes(x.try_into().unwrap())).ok_or_else(|| "file too short".to_string()) };
    if b.get(..4) != Some(b"KIN2") || u(4)? != 2 { return Err("not a KIN2 file".into()); }
    let (np, ni, nl) = (u(8)? as usize, u(12)? as usize, u(16)? as usize);
    let (qbits, nbits) = (u(24)?, u(28)?);
    let chord = f32::from_bits(u(32)?);
    let lo = [d(36)?, d(44)?, d(52)?];
    let hi = [d(60)?, d(68)?, d(76)?];
    let n = u(84)? as usize;
    let mut f = DecodedFile { parts: np, insts: ni, levels: nl, faces: u(20)?, qbits, nbits, chord, lo, hi, boxes: vec![([0.0; 3], [0.0; 3]); np], chunks: (0..np).map(|_| vec![]).collect(), edges: vec![None; np], inst: vec![], tree: String::new(), colors: vec![] };
    let mut todo = vec![];
    for i in 0..n {
        let o = HEADER + ENTRY * i;
        let tag = b.get(o..o + 4).ok_or("short table")?;
        let (part, level, at, len, a, c) = (u(o + 4)? as usize, u(o + 8)? as usize, u(o + 12)? as usize, u(o + 16)? as usize, u(o + 20)? as usize, u(o + 24)? as usize);
        let data = b.get(at..at + len).ok_or("section outside the file")?;
        if part >= np && tag != b"INST" && tag != b"TREE" && tag != b"COLR" { return Err("part out of range".into()); }
        match tag {
            b"PBOX" => f.boxes[part] = ([d(at)?, d(at + 8)?, d(at + 16)?], [d(at + 24)?, d(at + 32)?, d(at + 40)?]),
            b"CHNK" => todo.push((part, level, data, a, c)),
            b"EDGE" => todo.push((part, usize::MAX, data, 0, 0)),
            b"INST" => f.inst = data.to_vec(),
            b"TREE" => f.tree = String::from_utf8_lossy(data).into_owned(),
            b"COLR" => f.colors = data[4..].chunks(4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect(),
            _ => {}
        }
    }
    for (part, level, data, nv, nt) in todo {
        let (lo, hi) = f.boxes[part];
        if level == usize::MAX {
            let (np_, ne) = kcore::kins2::edge_counts(data).ok_or("short edges")?;
            let (mut sc, mut col, mut p, mut e) = (vec![0u16; 3 * np_], vec![0u32; ne], vec![0f32; 3 * np_], vec![0u32; 6 * ne]);
            kcore::kins2::decode_edges(data, &lo, &hi, qbits, &mut sc, &mut col, &mut p, &mut e).ok_or("damaged edges")?;
            f.edges[part] = Some((p, e));
        } else {
            let (mut sc, mut p, mut t, mut fc, mut nc) = (vec![0u16; kcore::kins2::scratch_len(nv)], vec![0f32; 3 * nv], vec![0u32; 3 * nt], vec![0u32; nt], vec![0i16; 9 * nt]);
            let has = kcore::kins2::decode_chunk(&data[4..], nv, nt, &lo, &hi, qbits, nbits, &mut sc, &mut p, &mut t, &mut fc, &mut nc).ok_or("damaged chunk")?;
            let err = f32::from_bits(u32::from_le_bytes([data[0], data[1], data[2], data[3]]));
            if f.chunks[part].len() != level { return Err("chunks out of order".into()); }
            f.chunks[part].push(Decoded { nv, nt, err, pos: p, tri: t, face: fc, nrm: has.then_some(nc) });
        }
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part() -> Part {
        let level = PartLevel { pos: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], tri: vec![[0, 1, 2]], face: vec![0], nrm: vec![] };
        Part { levels: vec![level], edges: vec![] }
    }

    #[test]
    fn header_table_and_bounds() {
        let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let s = Scene {
            chord: 0.5, errs: vec![0.0], parts: vec![part()], faces: 2, tree: "{}".into(), colors: vec![],
            insts: vec![Placement { part: 0, face0: 0, m: id, t: [0.0; 3] }, Placement { part: 0, face0: 1, m: id, t: [10.0, 0.0, 0.0] }],
        };
        assert_eq!(s.triangles(), 2);
        let (lo, hi) = s.bounds();
        assert_eq!((lo[0], hi[0]), (0.0, 11.0));
        let b = bytes(&s);
        assert_eq!(&b[..4], b"KIN2");
        let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!((u(4), u(8), u(12), u(16), u(20), u(24), u(28)), (2, 1, 2, 1, 2, QUANT_BITS, NORMAL_BITS));
        let t = table(&b).unwrap();
        let tags: Vec<&[u8; 4]> = t.iter().map(|e| &e.tag).collect();
        assert_eq!(tags, [b"PBOX", b"CHNK", b"INST", b"TREE"]);
        assert_eq!(u(88) as usize, HEADER + ENTRY * 4, "the body starts after the table");
        assert!(t.iter().all(|e| e.at % 4 == 0), "sections are word aligned");
    }

    #[test]
    fn a_chunk_round_trips_within_the_declared_quantization() {
        // a quad folded along its diagonal: one vertex pair shared by two triangles with normals 90 degrees apart (split) and one smooth pair
        let pos = vec![[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 3.0, 1.0], [0.0, 3.0, 1.0], [2.0, 1.5, 0.5]];
        let up: [f32; 3] = [0.0, 0.0, 1.0];
        let side: [f32; 3] = [1.0, 0.0, 0.0];
        let l = PartLevel { pos: pos.clone(), tri: vec![[0, 1, 4], [1, 2, 4], [2, 3, 4]], face: vec![3, 3, 9], nrm: vec![[up; 3], [up, side, up], [side; 3]] };
        let s = Scene { chord: 0.1, errs: vec![0.0], parts: vec![Part { levels: vec![l], edges: vec![] }], insts: vec![Placement { part: 0, face0: 0, m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] }], faces: 10, tree: String::new(), colors: vec![] };
        let d = read(&bytes(&s)).unwrap();
        let c = &d.chunks[0][0];
        assert_eq!((c.nt, c.face.clone()), (3, vec![3, 3, 9]));
        assert!(c.nv > 5, "vertices with different corner normals are split: {}", c.nv);
        let diag = (16.0f64 + 9.0 + 1.0).sqrt();
        let bound = diag / (2.0 * ((1u32 << QUANT_BITS) - 1) as f64) * 1.0001 + 1e-6;
        let nrm = c.nrm.as_ref().unwrap();
        for t in 0..3 {
            for k in 0..3 {
                let p = &c.pos[3 * c.tri[3 * t + k] as usize..][..3];
                let want = pos[s.parts[0].levels[0].tri[t][k] as usize];
                let e = (0..3).map(|a| (p[a] as f64 - want[a]).powi(2)).sum::<f64>().sqrt();
                assert!(e <= bound, "position error {e} > {bound}");
                let n = &nrm[9 * t + 3 * k..][..3];
                let w = s.parts[0].levels[0].nrm[t][k];
                let dot = (0..3).map(|a| n[a] as f64 / 32767.0 * w[a] as f64).sum::<f64>();
                assert!(dot > (1.2f64.to_radians()).cos(), "normal differs by {} degrees", dot.min(1.0).acos().to_degrees());
            }
        }
    }
}
