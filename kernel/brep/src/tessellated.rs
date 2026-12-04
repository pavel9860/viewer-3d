//! AP242 tessellated surface geometry (ISO 10303-242 `tessellated_geometry`): triangulated faces and surface sets with
//! triangles, strips and fans over a `COORDINATES_LIST`.
//!
//! Point numbers are 1-based; when `pnindex` is not empty a point number is a position in it and the entry is the
//! index into the coordinate list. A strip (v1 v2 v3 v4 ...) gives (v1 v2 v3) (v3 v2 v4) (v3 v4 v5) ...: every
//! other triangle is flipped so all keep one orientation; a fan (v1 v2 v3 ...) gives (v1 v2 v3) (v1 v3 v4) ...
//! The normals list holds one normal for all points or one per point; the winding of each set is made to agree with
//! them (the sum of the corner normals against the geometric normal), since the lists do not state it.
use crate::geom::*;
use crate::p21::*;
use crate::step::M;
use std::collections::HashSet;

pub struct TriSet {
    pub id: u32,
    pub pos: Vec<V>,
    pub tri: Vec<[u32; 3]>,
    /// the exact face, shell or solid the triangles stand for (`geometric_link`, or that of the container)
    pub link: Option<u32>,
    /// reached from an annotation occurrence (a PMI symbol), not from the product's shape
    pub annotation: bool,
}

pub const FACES: [&str; 4] = ["TRIANGULATED_FACE", "COMPLEX_TRIANGULATED_FACE", "TRIANGULATED_SURFACE_SET", "COMPLEX_TRIANGULATED_SURFACE_SET"];

/// the points a point-number list refers to, as indices into the coordinate list (0-based)
fn resolve(pn: &[i64], n: usize, i: i64) -> Option<u32> {
    let k = if pn.is_empty() { i } else { *pn.get(usize::try_from(i.checked_sub(1)?).ok()?)? };
    (k >= 1 && k as usize <= n).then(|| (k - 1) as u32)
}

fn ints(l: Args) -> R<Vec<i64>> { l.nums().map(|v| v.into_iter().map(|x| x as i64).collect()) }

/// the triangles of strips and fans (and plain triangles) as point numbers, and the number of lists too short or too long
/// to make triangles
fn lists(l: Option<Args<'_>>) -> Vec<R<Args<'_>>> { l.into_iter().flat_map(|t| (0..t.len()).map(move |i| t.list(i))).collect() }

fn triangles(tri: Option<Args>, strips: Option<Args>, fans: Option<Args>) -> R<(Vec<[i64; 3]>, usize)> {
    let (mut out, mut malformed) = (vec![], 0);
    for l in lists(tri) { let v = ints(l?)?; if v.len() == 3 { out.push([v[0], v[1], v[2]]); } else { malformed += 1; } }
    for l in lists(strips) {
        let v = ints(l?)?;
        if v.len() < 3 { malformed += 1; }
        for k in 0..v.len().saturating_sub(2) { out.push(if k % 2 == 0 { [v[k], v[k + 1], v[k + 2]] } else { [v[k + 1], v[k], v[k + 2]] }); }
    }
    for l in lists(fans) {
        let v = ints(l?)?;
        if v.len() < 3 { malformed += 1; }
        for k in 1..v.len().saturating_sub(1) { out.push([v[0], v[k], v[k + 1]]); }
    }
    Ok((out, malformed))
}

fn read_one(m: &M, x: &Ent, name: &str, warnings: &mut Vec<String>) -> R<TriSet> {
    let a = m.e.args_of(x);
    let cid = a.rf(1)?;
    let cl = m.e.args(cid)?.list(2)?;
    let mm = m.mm(cid);
    let pos: Vec<V> = (0..cl.len()).map(|i| { let c = cl.list(i)?; Ok([(c.num(0)? * mm - m.off[0]) * m.sc, (c.num(1)? * mm - m.off[1]) * m.sc, (c.num(2)? * mm - m.off[2]) * m.sc]) }).collect::<R<_>>()?;
    let face = name.ends_with("_FACE");
    // faces carry geometric_link before pnindex
    let (link, k) = if face { (a.opt_ref(4)?, 5) } else { (None, 4) };
    let pn = ints(a.list(k)?)?;
    let complex = name.starts_with("COMPLEX");
    let nrm = a.list(3)?;
    let normals: Vec<V> = (0..nrm.len()).map(|i| { let c = nrm.list(i)?; Ok([c.num(0)?, c.num(1)?, c.num(2)?]) }).collect::<R<_>>()?;
    let (t, malformed) = if complex { triangles(None, Some(a.list(k + 1)?), Some(a.list(k + 2)?))? } else { triangles(Some(a.list(k + 1)?), None, None)? };
    let (mut tri, mut bad, mut degenerate) = (Vec::with_capacity(t.len()), 0, 0);
    let (mut agree, mut against) = (0usize, 0usize);
    for p in t {
        let idx: Option<Vec<u32>> = p.iter().map(|&i| resolve(&pn, pos.len(), i)).collect();
        let Some(i) = idx else { bad += 1; continue };
        let (q, r, s) = (pos[i[0] as usize], pos[i[1] as usize], pos[i[2] as usize]);
        if i[0] == i[1] || i[1] == i[2] || i[0] == i[2] { degenerate += 1; continue; } // a repeated point number
        let g = cross(sub(r, q), sub(s, q));
        let n = if normals.len() == 1 { Some(normals[0]) } else if normals.len() == pos.len() { Some(addv(normals[i[0] as usize], addv(normals[i[1] as usize], normals[i[2] as usize]))) } else { None };
        if let Some(n) = n { if dot(g, n) >= 0.0 { agree += 1 } else { against += 1 } }
        tri.push([i[0], i[1], i[2]]);
    }
    let said: Vec<String> = [(bad, "triangles refer to points outside the coordinate list"), (degenerate, "degenerate"), (malformed, "malformed")].iter()
        .filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    if !said.is_empty() { warnings.push(format!("#{}: {}", x.id, said.join(", "))); }
    if against > agree { for t in tri.iter_mut() { t.swap(1, 2); } }
    Ok(TriSet { id: x.id, pos, tri, link, annotation: false })
}

/// every triangulated face and surface set of the file, with the links of its tessellated solid or shell
pub fn read(m: &M, warnings: &mut Vec<String>) -> Vec<TriSet> {
    let e = &m.e;
    let tys: Vec<u32> = FACES.iter().filter_map(|n| e.ty(n)).collect();
    if tys.is_empty() { return vec![]; }
    let mut out = vec![];
    for x in e.ents().iter().filter(|x| tys.contains(&x.ty)) {
        match read_one(m, x, e.name(x.ty), warnings) { Ok(t) => out.push(t), Err(er) => warnings.push(format!("#{}: {er}", x.id)) }
    }
    // tessellated solids and shells give their items the link of the exact solid or shell
    for n in ["TESSELLATED_SOLID", "TESSELLATED_SHELL"] {
        let Some(ty) = e.ty(n) else { continue };
        for x in e.ents().iter().filter(|x| x.ty == ty) {
            let a = e.args_of(x);
            let (Ok(items), Ok(link)) = (a.list(1).and_then(|l| l.refs()), a.opt_ref(2)) else { continue };
            let items: HashSet<u32> = items.into_iter().collect();
            for t in out.iter_mut().filter(|t| items.contains(&t.id)) { if t.link.is_none() { t.link = link; } }
        }
    }
    // annotation: what an annotation occurrence draws, and the items of a draughting model; only the tessellated sets
    // below them, never the part's shape those symbols point at
    let mut seeds: Vec<u32> = vec![];
    if let Some(ty) = e.ty("TESSELLATED_ANNOTATION_OCCURRENCE") {
        for x in e.ents().iter().filter(|x| x.ty == ty) { seeds.extend(e.args_of(x).rf(2)); }
    }
    for x in e.ents().iter().filter(|x| e.kind(x).starts_with("DRAUGHTING_MODEL")) { seeds.extend(e.args_of(x).list(1).and_then(|l| l.refs()).unwrap_or_default()); }
    let mut note = HashSet::new();
    while let Some(i) = seeds.pop() {
        let Some(y) = e.peek(i) else { continue };
        if !note.insert(i) { continue; }
        if matches!(e.kind(y).as_ref(), "TESSELLATED_GEOMETRIC_SET" | "TESSELLATED_ANNOTATION_OCCURRENCE") { e.args_of(y); seeds.extend(e.refs_of(y)); }
    }
    for t in out.iter_mut() { t.annotation = note.contains(&t.id); }
    out
}

/// Append the triangles of `sets` to a mesh's columns, the set number k getting face id `first_face + k`; `nrm` (when
/// the mesh has corner normals) gets the flat normal of each triangle.
pub fn append(pos: &mut Vec<V>, tri: &mut Vec<[u32; 3]>, face: &mut Vec<u32>, mut nrm: Option<&mut Vec<crate::mesh_attr::Corner>>, first_face: u32, sets: &[&TriSet]) {
    for (k, s) in sets.iter().enumerate() {
        let v0 = pos.len() as u32;
        pos.extend(s.pos.iter().copied());
        for t in &s.tri {
            tri.push(t.map(|i| i + v0));
            face.push(first_face + k as u32);
            if let Some(n) = nrm.as_deref_mut() {
                let [a, b, c] = t.map(|i| s.pos[i as usize]);
                let g = unit(cross(sub(b, a), sub(c, a))).map(|x| x as f32);
                n.push([g; 3]);
            }
        }
    }
}
