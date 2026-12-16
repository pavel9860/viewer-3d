//! STEP assembly structure and placed meshes.
//!
//! Rules implemented (ISO 10303-41 product structure, -43 representation structure, -214/-203/-242 usage):
//! - A product is placed in an assembly by a NEXT_ASSEMBLY_USAGE_OCCURRENCE (NAUO): its `relating` product definition
//!   is the parent, its `related` product definition the child. The NAUO's placement is the
//!   REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION of the CONTEXT_DEPENDENT_SHAPE_REPRESENTATION whose
//!   PRODUCT_DEFINITION_SHAPE defines that NAUO. Its ITEM_DEFINED_TRANSFORMATION takes the frame `transform_item_1`
//!   (in `rep_1`) onto the frame `transform_item_2` (in `rep_2`): p -> F2 F1^-1 p. Which of the two representations
//!   belongs to the child is read from the shape definitions; the transformation is inverted when `rep_1` is the
//!   parent's.
//! - A MAPPED_ITEM in a representation places a REPRESENTATION_MAP's mapped representation: the map origin frame is
//!   taken onto the target, an AXIS2_PLACEMENT_3D or a CARTESIAN_TRANSFORMATION_OPERATOR_3D (which may scale and
//!   mirror). Used for a parent that has no NAUO children.
//! - Placements compose down the tree; a part used n times is n instances of one node. Faces are the part's own
//!   (`Structure::nodes`), in its own coordinates; the instance transform moves them.
//!
//! The placed mesh tessellates each part once and bakes every instance: positions, normals (by the inverse
//! transpose), edge polylines and winding (reversed for a transform with negative determinant) are transformed,
//! and the face ids continue per instance, so they are unique.
use brep::geom::*;
use brep::mesh_attr::{Corner, MeshEdge};
use crate::p21::*;
use crate::step::{first_string, import_subset, model, Units, M};
use crate::style::Rgba;
use brep::tess::{tessellate, Mesh, Opts};
use brep::topo::*;
use std::collections::{HashMap, HashSet};

/// p -> R p + t, R by rows
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xf { pub r: [V; 3], pub t: V }
impl Xf {
    pub const ID: Xf = Xf { r: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] };
    pub fn apply(&self, p: V) -> V { addv(rot(&self.r, p), self.t) }
    /// self after inner: p -> self(inner(p))
    pub fn after(&self, inner: &Xf) -> Xf {
        let mut r = [[0.0; 3]; 3];
        for i in 0..3 { for j in 0..3 { r[i][j] = (0..3).map(|k| self.r[i][k] * inner.r[k][j]).sum(); } }
        Xf { r, t: self.apply(inner.t) }
    }
    pub fn det(&self) -> f64 { dot(self.r[0], cross(self.r[1], self.r[2])) }
    pub fn inverse(&self) -> Option<Xf> {
        let d = self.det();
        if !(d.abs() > 1e-300) { return None; }
        let (a, b, cc) = (self.r[0], self.r[1], self.r[2]);
        // rows of the inverse are the columns of the cofactor matrix over det: inv = [b x c, c x a, a x b]^T / det
        let cols = [cross(b, cc), cross(cc, a), cross(a, b)];
        let r = [0, 1, 2].map(|i| [cols[0][i] / d, cols[1][i] / d, cols[2][i] / d]);
        let inv = Xf { r, t: [0.0; 3] };
        Some(Xf { r, t: mulv(inv.apply(self.t), -1.0) })
    }
    /// the transform of normals: inverse transpose of R (rows)
    fn normal_rows(&self) -> [V; 3] {
        let (a, b, c) = (self.r[0], self.r[1], self.r[2]);
        let d = self.det();
        // (R^-T) rows = columns of R^-1 ... = cofactor rows / det
        [mulv(cross(b, c), 1.0 / d), mulv(cross(c, a), 1.0 / d), mulv(cross(a, b), 1.0 / d)]
    }
}

/// one NAUO with its placement of the child in the parent (`local`: child -> parent coordinates)
#[derive(Clone, Debug)]
pub struct Occurrence { pub nauo: u32, pub parent: u32, pub child: u32, pub local: Xf }

/// a placed use of a node's faces
#[derive(Clone, Debug)]
pub struct Instance { pub node: u32, /** the root product definition the path starts from */ pub root: u32, pub xf: Xf, /** the NAUO or MAPPED_ITEM ids from the root */ pub path: Vec<u32> }

#[derive(Default, Debug)]
pub struct Structure {
    pub occurrences: Vec<Occurrence>,
    /// node (a PRODUCT_DEFINITION id, or the representation id of a mapped representation without one) -> its own faces
    pub nodes: HashMap<u32, Vec<u32>>,
    /// node -> product id string
    pub names: HashMap<u32, String>,
    /** NAUO or MAPPED_ITEM id -> its name (the occurrence's own label) */
    pub labels: HashMap<u32, String>,
    pub instances: Vec<Instance>,
    /// things that could not be resolved (a placement without a transformation, an unsupported operator ...)
    pub notes: Vec<String>,
}

/// who refers to whom, and every product's own shape representation
struct Ctx<'a> { m: &'a M, e: &'a Model, parents: HashMap<u32, Vec<u32>>, shapes: HashSet<u32> }
impl<'a> Ctx<'a> {
    fn new(m: &'a M) -> Ctx<'a> {
        let e = &m.e;
        let mut parents: HashMap<u32, Vec<u32>> = HashMap::new();
        for x in e.ents() { for r in e.refs_of(x) { parents.entry(r).or_default().push(x.id); } }
        let sdr = e.ty("SHAPE_DEFINITION_REPRESENTATION").unwrap_or(u32::MAX - 1);
        let shapes = e.ents().iter().filter(|x| x.ty == sdr).filter_map(|x| e.args_of(x).rf(1).ok()).collect();
        Ctx { m, e, parents, shapes }
    }
    fn up(&self, ids: &[u32], name: &str) -> Vec<u32> {
        // a product definition is also its subtype with associated documents
        let names: &[&str] = if name == "PRODUCT_DEFINITION" { &["PRODUCT_DEFINITION", "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS"] } else { &[name] };
        let ts: Vec<u32> = names.iter().filter_map(|n| self.e.ty(n)).collect();
        ids.iter().flat_map(|i| self.parents.get(i).into_iter().flatten()).copied().filter(|p| self.e.peek(*p).is_some_and(|x| ts.contains(&x.ty))).collect()
    }
    /// the representations of a product definition: its own shape representations and those related to them that are
    /// no product's own shape (its B-rep)
    fn pd_reps(&self, pd: u32) -> Vec<u32> {
        let e = self.e;
        let pds = self.up(&[pd], "PRODUCT_DEFINITION_SHAPE");
        let own: Vec<u32> = self.up(&pds, "SHAPE_DEFINITION_REPRESENTATION").iter().filter_map(|&s| e.args(s).ok()?.rf(1).ok()).collect();
        let mut reps = own.clone();
        for &r in &own {
            for &rel in self.parents.get(&r).into_iter().flatten() {
                let Some(rx) = e.peek(rel) else { continue };
                if !e.kind(rx).contains("RELATIONSHIP") { continue; }
                for o in e.refs_of(rx) {
                    if o != r && !self.shapes.contains(&o) && e.peek(o).is_some_and(|x| e.kind(x).contains("REPRESENTATION")) && !reps.contains(&o) { reps.push(o); }
                }
            }
        }
        reps
    }
    /// the ADVANCED_FACEs and the triangulated sets reached from the representations, not through other products' shapes,
    /// mapped items or annotations (PMI symbols are drawn from annotation occurrences and are no part of the shape)
    fn faces_of(&self, reps: &[u32]) -> Vec<u32> {
        let e = self.e;
        let mapped = e.ty("MAPPED_ITEM").unwrap_or(u32::MAX - 1);
        let tess: Vec<u32> = crate::tessellated::FACES.iter().filter_map(|n| e.ty(n)).collect();
        let (mut faces, mut seen, mut todo) = (vec![], HashSet::new(), reps.to_vec());
        while let Some(i) = todo.pop() {
            if !seen.insert(i) { continue; }
            let Some(x) = e.peek(i) else { continue };
            if x.ty == ADVANCED_FACE || x.ty == FACE_SURFACE || tess.contains(&x.ty) { faces.push(i); continue; }
            if x.ty == mapped { continue; }
            let k = e.kind(x);
            if k.contains("ANNOTATION") || k.starts_with("DRAUGHTING_MODEL") { continue; }
            for r in e.refs_of(x) { if !seen.contains(&r) && !self.shapes.contains(&r) { todo.push(r); } }
        }
        faces.sort_unstable();
        faces
    }
}

/// The faces of one product (by its PRODUCT id string, e.g. "P-100"), in the part's coordinates. An unknown id
/// is an error listing the products in the file.
pub fn product_faces(raw: &[u8], m: &M, id: &str) -> R<Vec<u32>> {
    let e = &m.e;
    let product = e.ty("PRODUCT").unwrap_or(u32::MAX - 1);
    let products: Vec<(u32, String)> = e.ents().iter().filter(|x| x.ty == product).filter_map(|x| Some((x.id, first_string(raw, x.at as usize)?))).collect();
    let Some(&(pid, _)) = products.iter().find(|(_, n)| n == id) else {
        let mut names: Vec<&str> = products.iter().map(|(_, n)| n.as_str()).collect();
        names.sort();
        return Err(Error { at: UNLOCATED, msg: format!("no product `{id}`; the file has {}", names.join(", ")) });
    };
    let c = Ctx::new(m);
    let pdf = c.up(&[pid], "PRODUCT_DEFINITION_FORMATION");
    let pdf = if pdf.is_empty() { c.up(&[pid], "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE") } else { pdf };
    let reps: Vec<u32> = c.up(&pdf, "PRODUCT_DEFINITION").into_iter().flat_map(|pd| c.pd_reps(pd)).collect();
    Ok(c.faces_of(&reps))
}

// ---------------------------------------------------------------------------------------------------- frames
/// a point in millimetres (the file's length unit of the point's representation applied)
fn point(m: &M, id: u32) -> R<V> { let c = m.e.args(id)?.list(1)?; let k = m.mm(id); Ok([c.num(0)? * k, c.num(1)? * k, c.num(2)? * k]) }
fn dir(m: &M, id: u32) -> R<V> { Ok(unit(point(m, id)?)) }

/// the transform of a frame: AXIS2_PLACEMENT_3D (columns x, y, z, origin) or CARTESIAN_TRANSFORMATION_OPERATOR_3D
/// (scale, possibly mirrored). Lengths in millimetres.
fn frame_of(m: &M, id: u32) -> R<Xf> {
    let e = &m.e;
    let x = e.ent(id)?;
    let a = e.args_of(x);
    match e.kind(x).as_ref() {
        "AXIS2_PLACEMENT_3D" => {
            let o = point(m, a.rf(1)?)?;
            let z = match a.opt_ref(2)? { Some(r) => dir(m, r)?, None => [0.0, 0.0, 1.0] };
            let xr = match a.opt_ref(3)? { Some(r) => dir(m, r)?, None if z[0].abs() < 0.9 => [1.0, 0.0, 0.0], None => [0.0, 1.0, 0.0] };
            let xa = unit(sub(xr, mulv(z, dot(xr, z))));
            Ok(Xf { r: frame(xa, cross(z, xa), z), t: o })
        }
        "CARTESIAN_TRANSFORMATION_OPERATOR_3D" if a.len() >= 6 => {
            let o = point(m, a.rf(3)?)?;
            let s = if a.get(4).is_ok_and(|v| matches!(v, Arg::Num(_))) { a.num(4)? } else { 1.0 };
            let u3 = match a.opt_ref(5)? { Some(r) => dir(m, r)?, None => [0.0, 0.0, 1.0] };
            let a1 = match a.opt_ref(1)? { Some(r) => dir(m, r)?, None => if u3[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] } };
            let u1 = unit(sub(a1, mulv(u3, dot(a1, u3))));
            // axis2 fixes the second axis (a mirror when it is the left-handed one); without it u3 x u1
            let u2 = match a.opt_ref(2)? {
                Some(r) => { let a2 = dir(m, r)?; unit(sub(sub(a2, mulv(u3, dot(a2, u3))), mulv(u1, dot(a2, u1)))) }
                None => cross(u3, u1),
            };
            Ok(Xf { r: frame(mulv(u1, s), mulv(u2, s), mulv(u3, s)), t: o })
        }
        k => Err(Error { at: x.at as usize, msg: format!("{k} is not a supported placement") }),
    }
}

// ---------------------------------------------------------------------------------------------------- structure
/// the NAUO's parent and child product definitions
fn nauo_ends(e: &Model, x: &Ent) -> Option<(u32, u32)> {
    let a = e.part(x.id, "PRODUCT_DEFINITION_RELATIONSHIP").ok().flatten().or_else(|| e.part(x.id, "NEXT_ASSEMBLY_USAGE_OCCURRENCE").ok().flatten())?;
    Some((a.rf(3).ok()?, a.rf(4).ok()?))
}

/// the placement of a child in its parent from a CONTEXT_DEPENDENT_SHAPE_REPRESENTATION's relationship
fn relationship_placement(c: &Ctx, rr: u32, parent_reps: &[u32], child_reps: &[u32]) -> R<Xf> {
    let (e, m) = (c.e, c.m);
    let err = |msg: &str| Error { at: UNLOCATED, msg: format!("#{rr}: {msg}") };
    let rel = e.part(rr, "REPRESENTATION_RELATIONSHIP")?.ok_or_else(|| err("no REPRESENTATION_RELATIONSHIP"))?;
    let rep1 = rel.rf(2)?;
    let wt = e.part(rr, "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")?.ok_or_else(|| err("no transformation"))?;
    let tr = wt.rf(0)?;
    let tx = e.ent(tr)?;
    if e.kind(tx) != "ITEM_DEFINED_TRANSFORMATION" { return Err(err(&format!("{} is not an ITEM_DEFINED_TRANSFORMATION", e.kind(tx)))); }
    let ta = e.args_of(tx);
    let (f1, f2) = (frame_of(m, ta.rf(2)?)?, frame_of(m, ta.rf(3)?)?);
    let t12 = f2.after(&f1.inverse().ok_or_else(|| err("singular source frame"))?);
    // rep_1 -> rep_2; the child's coordinates go to the parent's
    if parent_reps.contains(&rep1) && !child_reps.contains(&rep1) { t12.inverse().ok_or_else(|| err("singular transformation")) } else { Ok(t12) }
}

/// The structure of the file: occurrences with their placements, each node's faces, and the placed instances.
/// Empty `instances` when the file has no assembly structure.
pub fn structure(raw: &[u8], m: &M) -> R<Structure> {
    let c = Ctx::new(m);
    let e = &m.e;
    let mut st = Structure::default();
    let ty = |n: &str| e.ty(n).unwrap_or(u32::MAX - 1);
    // NAUO -> its CDSR's relationship
    let (cdsr, pds_ty, nauo_ty) = (ty("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION"), ty("PRODUCT_DEFINITION_SHAPE"), ty("NEXT_ASSEMBLY_USAGE_OCCURRENCE"));
    let mut rel_of: HashMap<u32, u32> = HashMap::new();
    for x in e.ents().iter().filter(|x| x.ty == cdsr) {
        let a = e.args_of(x);
        let (Ok(rr), Ok(pds)) = (a.rf(0), a.rf(1)) else { continue };
        let Some(p) = e.peek(pds) else { continue };
        if p.ty != pds_ty { continue; }
        if let Ok(def) = e.args_of(p).rf(2) { rel_of.insert(def, rr); }
    }
    // rep -> product definition, for the mapped items
    let pd_tys = [ty("PRODUCT_DEFINITION"), ty("PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS")];
    let pds: Vec<u32> = e.ents().iter().filter(|x| pd_tys.contains(&x.ty)).map(|x| x.id).collect();
    let reps: HashMap<u32, Vec<u32>> = pds.iter().map(|&p| (p, c.pd_reps(p))).collect();
    let mut rep_pd: HashMap<u32, u32> = HashMap::new();
    for (&p, rs) in &reps { for &r in rs { rep_pd.entry(r).or_insert(p); } }
    for x in e.ents() {
        let is_nauo = x.ty == nauo_ty || (x.ty == COMPLEX && e.part(x.id, "NEXT_ASSEMBLY_USAGE_OCCURRENCE").ok().flatten().is_some());
        let ends = if is_nauo { nauo_ends(e, x) } else { None };
        let Some((parent, child)) = ends else { continue };
        let none = vec![];
        let local = match rel_of.get(&x.id) {
            Some(&rr) => match relationship_placement(&c, rr, reps.get(&parent).unwrap_or(&none), reps.get(&child).unwrap_or(&none)) {
                Ok(t) => t,
                Err(er) => { st.notes.push(format!("NAUO #{}: {}", x.id, er.msg)); Xf::ID }
            },
            None => { st.notes.push(format!("NAUO #{} has no placement (identity used)", x.id)); Xf::ID }
        };
        st.occurrences.push(Occurrence { nauo: x.id, parent, child, local });
    }
    // children of each node: NAUO occurrences, else the mapped items of the node's representations
    let mut kids: HashMap<u32, Vec<(u32, Xf, u32)>> = HashMap::new();
    for o in &st.occurrences { if let Some(n) = e.ent(o.nauo).ok().and_then(|x| first_string(raw, x.at as usize)) { st.labels.insert(o.nauo, n); } }
    for o in &st.occurrences { kids.entry(o.parent).or_default().push((o.child, o.local, o.nauo)); }
    let (mapped, rmap) = (ty("MAPPED_ITEM"), ty("REPRESENTATION_MAP"));
    for x in e.ents().iter().filter(|x| x.ty == mapped) {
        let a = e.args_of(x);
        let place = (|| -> R<(u32, u32, Xf)> {
            let map = a.rf(1)?;
            let mp = e.ent(map)?;
            if mp.ty != rmap { return Err(Error { at: x.at as usize, msg: "mapping source is not a REPRESENTATION_MAP".into() }); }
            let ma = e.args_of(mp);
            // annotations and camera models are mapped too: only a representation with faces is a component
            let child_rep = ma.rf(1)?;
            if c.faces_of(&rep_pd.get(&child_rep).map_or(vec![child_rep], |p| reps[p].clone())).is_empty() { return Err(Error { at: 0, msg: String::new() }); }
            let origin = frame_of(m, ma.rf(0)?)?;
            let target = frame_of(m, a.rf(2)?)?;
            let t = target.after(&origin.inverse().ok_or(Error { at: mp.at as usize, msg: "singular map origin".into() })?);
            let parent_rep = c.parents.get(&x.id).into_iter().flatten().copied().find(|&p| e.peek(p).is_some_and(|q| e.kind(q).contains("REPRESENTATION")));
            Ok((parent_rep.ok_or(Error { at: x.at as usize, msg: "mapped item in no representation".into() })?, child_rep, t))
        })();
        match place {
            Ok((prep, crep, t)) => {
                let (parent, child) = (rep_pd.get(&prep).copied().unwrap_or(prep), rep_pd.get(&crep).copied().unwrap_or(crep));
                if !st.occurrences.iter().any(|o| o.parent == parent) {
                    kids.entry(parent).or_default().push((child, t, x.id));
                    if let Some(n) = first_string(raw, x.at as usize).filter(|n| !n.is_empty()) { st.labels.insert(x.id, n); }
                }
                for n in [parent, child] { st.nodes.entry(n).or_insert_with(|| if pds.contains(&n) { c.faces_of(&reps[&n]) } else { c.faces_of(&[n]) }); }
            }
            Err(er) => if !er.msg.is_empty() { st.notes.push(format!("MAPPED_ITEM #{}: {}", x.id, er.msg)) },
        }
    }
    // a parent with NAUO children ignores its mapped items (the same placement stated twice)
    for p in &pds { st.nodes.insert(*p, c.faces_of(&reps[p])); }
    if brep::debug("assembly") { for p in pds.iter().take(8) { eprintln!("pd #{p}: reps {:?} faces {}", reps[p], st.nodes[p].len()); } }
    for &n in kids.clone().keys() { st.nodes.entry(n).or_insert_with(|| c.faces_of(&[n])); }
    let product = ty("PRODUCT");
    for &p in &pds {
        let name = (|| {
            let pdf = e.args(p).ok()?.rf(2).ok()?;
            let prod = e.args(pdf).ok()?.rf(2).ok()?;
            let pe = e.ent(prod).ok()?;
            if pe.ty != product { return None; }
            first_string(raw, pe.at as usize)
        })();
        if let Some(n) = name { st.names.insert(p, n); }
    }
    if kids.is_empty() { return Ok(st); }
    // instances: the roots are nodes that are nobody's child
    let children: HashSet<u32> = kids.values().flatten().map(|k| k.0).collect();
    let mut roots: Vec<u32> = st.nodes.iter().filter(|(n, f)| !children.contains(n) && (!f.is_empty() || kids.contains_key(n))).map(|(n, _)| *n).collect();
    roots.sort_unstable();
    let mut inst = vec![];
    fn walk(root: u32, n: u32, xf: Xf, path: &mut Vec<u32>, kids: &HashMap<u32, Vec<(u32, Xf, u32)>>, nodes: &HashMap<u32, Vec<u32>>, out: &mut Vec<Instance>, notes: &mut Vec<String>) {
        if path.len() > 64 || out.len() > 1_000_000 { notes.push(format!("assembly deeper than 64 levels or over a million instances below #{n}: cut")); return; }
        if nodes.get(&n).is_some_and(|f| !f.is_empty()) { out.push(Instance { node: n, root, xf, path: path.clone() }); }
        for &(c, local, id) in kids.get(&n).into_iter().flatten() {
            path.push(id);
            walk(root, c, xf.after(&local), path, kids, nodes, out, notes);
            path.pop();
        }
    }
    for r in roots { walk(r, r, Xf::ID, &mut vec![], &kids, &st.nodes, &mut inst, &mut st.notes); }
    // faces no instance reaches stay where they are
    let placed: HashSet<u32> = inst.iter().flat_map(|i| st.nodes[&i.node].iter().copied()).collect();
    let orphans: Vec<u32> = e.ents().iter().filter(|x| (x.ty == ADVANCED_FACE || x.ty == FACE_SURFACE) && !placed.contains(&x.id)).map(|x| x.id).collect();
    if !orphans.is_empty() {
        st.notes.push(format!("{} faces belong to no placed product; kept at the origin", orphans.len()));
        st.nodes.insert(u32::MAX, orphans);
        inst.push(Instance { node: u32::MAX, root: u32::MAX, xf: Xf::ID, path: vec![] });
    }
    st.instances = inst;
    Ok(st)
}

// ---------------------------------------------------------------------------------------------------- placed mesh
/// the placed mesh of an assembly file, in coordinates centred and scaled to a unit bounding-box diagonal
/// one detail level of the placed mesh (normalized coordinates): `tag` is the face id of the placed mesh's face column
pub struct PlacedLevel { pub fell: usize, pub err: f64, pub pos: Vec<V>, pub tri: Vec<[u32; 3]>, pub tag: Vec<u32>, pub nrm: Vec<Corner> }
pub struct Placed { pub tree: String, pub mesh: Mesh, pub levels: Vec<PlacedLevel>, pub diag: f64, /** model units = normalized * diag + off */ pub off: V, pub structure: Structure, pub parts: usize, /** colour per face id of the placed mesh (0: none) */ pub colors: Vec<Rgba> }

/// Tessellate every distinct part once (chord relative to the placed model's diagonal) and bake its instances.
/// None when the file has no assembly structure.
pub fn placed_mesh(raw: &[u8], chord: f64, edge_ratio: f64, workers: usize) -> R<Option<Placed>> {
    with_parts(raw, chord, edge_ratio, workers, bake_placed)
}

/// every distinct part of an assembly file, tessellated once (the common step of the baked and the instanced placed meshes)
pub(crate) struct Parts<'a> {
    pub st: Structure,
    pub im: &'a crate::step::Import,
    pub parts: Vec<Body>,
    pub meshes: Vec<(Mesh, usize)>,
    pub extras: Vec<Vec<&'a crate::tessellated::TriSet>>,
    pub index: HashMap<u32, usize>,
    pub chord: f64,
    pub diag: f64,
    pub off: V,
    pub workers: usize,
}

/// import the assembly's faces, split them into distinct parts, measure the placed model and tessellate each part, then hand
/// them to `f`; None when the file has no assembly structure
pub(crate) fn with_parts<T>(raw: &[u8], chord: f64, edge_ratio: f64, workers: usize, f: impl FnOnce(Parts) -> T) -> R<Option<T>> {
    let (mut m, tol) = model(raw, workers)?;
    let st = structure(raw, &m)?;
    if st.instances.is_empty() { return Ok(None); }
    let all: HashSet<u32> = st.instances.iter().flat_map(|i| st.nodes[&i.node].iter().copied()).collect();
    let im = import_subset(raw, &mut m, tol, Units::Model, Some(&all), workers)?;
    let body = &im.body;
    let by_src: HashMap<u32, Id<Face>> = body.faces.iter().map(|(id, f)| (f.origin.src, id)).collect();
    // each distinct part as a body of its own (sewn: surface models arrive as loose faces), and the box of its vertices
    let mut nodes: Vec<u32> = st.instances.iter().map(|i| i.node).collect::<HashSet<_>>().into_iter().collect();
    nodes.sort_unstable();
    let parts: Vec<Body> = nodes.iter().map(|n| {
        let ids: Vec<Id<Face>> = st.nodes[n].iter().filter_map(|f| by_src.get(f).copied()).collect();
        let mut b = body.extract(&ids);
        let tol = b.tol;
        brep::sew::sew(&mut b, tol);
        b
    }).collect();
    let index: HashMap<u32, usize> = nodes.iter().enumerate().map(|(i, &n)| (n, i)).collect();
    // the triangulated sets of each part's shape that have no exact geometry: placed with the part
    let extras: Vec<Vec<&crate::tessellated::TriSet>> = nodes.iter().map(|n| { let ids: HashSet<u32> = st.nodes[n].iter().copied().collect(); im.loose_tess().filter(|t| ids.contains(&t.id)).collect() }).collect();
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for i in &st.instances {
        let own = parts[index[&i.node]].vertices.iter().map(|(_, v)| v.p).chain(extras[index[&i.node]].iter().flat_map(|t| t.pos.iter().copied()));
        for q in own { let p = i.xf.apply(q); for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
    }
    if lo[0] > hi[0] { return Ok(None); }
    let diag = norm(sub(hi, lo)).max(1e-9);
    let off = mulv(addv(lo, hi), 0.5);
    let o = Opts { chord: chord * diag, edge_ratio, ..Default::default() };
    let meshes: Vec<(Mesh, usize)> = brep::par::map(parts.len(), workers.min(parts.len()).max(1), |k| {
        let faces: Vec<Id<Face>> = parts[k].shell_faces().collect();
        (tessellate(&parts[k], &faces, &o, 1).0, faces.len())
    });
    Ok(Some(f(Parts { st, im: &im, parts, meshes, extras, index, chord, diag, off, workers })))
}

/// bake every instance of the parts into one mesh (and its levels)
fn bake_placed(p: Parts) -> Placed {
    let Parts { st, im, parts, meshes, extras, index, chord, diag, off, workers } = p;

    let sc = 1.0 / diag;
    let mut out = Mesh::default();
    let mut colors: Vec<Rgba> = vec![];
    let mut face0 = 0u32;
    let mut ranges: Vec<[usize; 6]> = vec![];
    for i in &st.instances {
        let (t0, e0, f0) = (out.tri.len(), out.edges.len(), face0 as usize);
        let (pm, nf) = &meshes[index[&i.node]];
        // normalized coordinates: (R p + t - off) * sc
        let xf = Xf { r: i.xf.r.map(|r| mulv(r, sc)), t: mulv(sub(i.xf.t, off), sc) };
        let (mirror, nrows, ex) = (i.xf.det() < 0.0, i.xf.normal_rows(), &extras[index[&i.node]]);
        bake(&mut out, pm, &xf, mirror, &nrows, face0);
        bake_sets(&mut out, ex, &xf, mirror, face0 + *nf as u32);
        colors.extend(instance_colors(i, &parts[index[&i.node]], ex, im));
        face0 += (*nf + ex.len()) as u32;
        ranges.push([t0, out.tri.len() - t0, e0, out.edges.len() - e0, f0, *nf + ex.len()]);
    }
    let tree = tree_json(&st, &ranges);
    let levels = placed_levels(&st, &parts, &meshes, &extras, &index, chord, diag, off, workers);
    Placed { tree, mesh: out, levels, diag, off, parts: parts.len(), structure: st, colors }
}

/// the colour of each face of an instance of `part` (its faces, then its triangulated sets `ex`): an instance's own colour (a
/// styled MAPPED_ITEM on its path, outermost first) overrides the faces'
fn instance_colors(i: &Instance, part: &Body, ex: &[&crate::tessellated::TriSet], im: &crate::step::Import) -> Vec<Rgba> {
    let nf = part.shell_faces().count();
    match i.path.iter().find_map(|p| im.styles.mapped.get(p)) {
        Some(&c) => vec![c; nf + ex.len()],
        None => {
            let mut v = crate::step::colors_of(part, &part.shell_faces().collect::<Vec<_>>(), &im.styles.leaf);
            v.extend(ex.iter().map(|t| im.styles.leaf.get(&t.id).copied().unwrap_or(0)));
            v
        }
    }
}

/// simplification levels per part
const N: usize = 10;
/// a part's simplified level with its corner normals and the number of corners that fell back to the nearest vertex's normal
type PartLevelData = (brep::simplify::Level, Vec<Corner>, usize);

/// Every distinct part simplified at the tolerances from a quarter of the chord, doubling (`diag`: the chord is relative to
/// the placed model's diagonal, parts are in model units), with corner normals evaluated on the surface at the simplified
/// vertices (the nearest-vertex normal where that fails): `[part][level]`.
fn part_levels(parts: &[Body], meshes: &[(Mesh, usize)], chord: f64, diag: f64, workers: usize) -> Vec<Vec<PartLevelData>> {
    use brep::simplify::levels_each;
    let tols: Vec<f64> = (0..N).map(|k| 0.25 * chord * (1u64 << k) as f64 * diag).collect();
    brep::par::map(parts.len(), workers.min(parts.len()).max(1), |k| {
        let (pm, _) = &meshes[k];
        if pm.tri.is_empty() { return (0..N).map(|_| (brep::simplify::Level::default(), vec![], 0)).collect(); }
        let faces: Vec<Id<Face>> = parts[k].shell_faces().collect();
        let lv = levels_each(&pm.pos, &pm.tri, &pm.face, &tols, 1);
        lv.into_iter().map(|l| {
            let fb = brep::mesh_attr::transfer_normals(pm, &l.pos, &l.tri, &l.tag, 1);
            let (n, fell) = brep::mesh_attr::exact_normals(&parts[k], &faces, &l.pos, &l.tri, &l.tag, 2.0 * (l.err + chord * diag), &fb, 1);
            (l, n, fell)
        }).collect()
    })
}

/// Detail levels of the placed model: every distinct part is simplified once (tolerances from a quarter of the chord,
/// doubling, in normalized units; parts are in model units, so times `diag`), its corner normals are evaluated on the
/// surface at the simplified vertices (the nearest-vertex normal where that fails), and each instance bakes the part's
/// level k. A level is kept when it has fewer triangles than the one before; its error is the largest of the parts'.
#[allow(clippy::too_many_arguments)]
fn placed_levels(st: &Structure, parts: &[Body], meshes: &[(Mesh, usize)], extras: &[Vec<&crate::tessellated::TriSet>], index: &HashMap<u32, usize>, chord: f64, diag: f64, off: V, workers: usize) -> Vec<PlacedLevel> {
    let sc = 1.0 / diag;
    let per = part_levels(parts, meshes, chord, diag, workers);
    let mut out: Vec<PlacedLevel> = vec![];
    let mut last = usize::MAX;
    #[allow(clippy::needless_range_loop)] for k in 0..N {
        let mut lv = PlacedLevel { fell: 0, err: 0.0, pos: vec![], tri: vec![], tag: vec![], nrm: vec![] };
        let mut face0 = 0u32;
        for i in &st.instances {
            let pi = index[&i.node];
            let (l, nrm, fell) = &per[pi][k];
            lv.fell += fell;
            let xf = Xf { r: i.xf.r.map(|r| mulv(r, sc)), t: mulv(sub(i.xf.t, off), sc) };
            let mirror = i.xf.det() < 0.0;
            let nrows = i.xf.normal_rows();
            let v0 = lv.pos.len() as u32;
            lv.pos.extend(l.pos.iter().map(|&p| xf.apply(p)));
            for (t, &f) in l.tri.iter().zip(&l.tag) {
                let t = t.map(|x| x + v0);
                lv.tri.push(if mirror { [t[0], t[2], t[1]] } else { t });
                lv.tag.push(f + face0);
            }
            for c in nrm {
                let c: Corner = c.map(|n| unit(rot(&nrows, n.map(|x| x as f64))).map(|x| x as f32));
                lv.nrm.push(if mirror { [c[0], c[2], c[1]] } else { c });
            }
            lv.err = lv.err.max(l.err * sc);
            // the triangulated sets are not simplified: every level carries them whole
            let mut sets = Mesh::default();
            bake_sets(&mut sets, &extras[pi], &xf, mirror, face0 + meshes[pi].1 as u32);
            let v0 = lv.pos.len() as u32;
            lv.pos.extend(sets.pos);
            lv.tri.extend(sets.tri.iter().map(|t| t.map(|x| x + v0)));
            lv.tag.extend(sets.face);
            lv.nrm.extend(sets.nrm);
            face0 += (meshes[pi].1 + extras[pi].len()) as u32;
        }
        if lv.tri.len() < last { last = lv.tri.len(); out.push(lv); }
    }
    out
}

/// An assembly's placed mesh kept as instances (`kins2`): each distinct part once with its levels and edges, the instances as
/// placements. A mirrored instance is a part of its own (reflected in x, so its placement keeps a positive determinant).
pub struct Instanced { pub scene: meshio::kins2::Scene, pub diag: f64, pub structure: Structure, /** distinct parts, mirrored uses counted apart */ pub parts: usize }

/// `placed_mesh` as instances; None when the file has no assembly structure; an error when an instance's transform is not a
/// rotation times a uniform scale (a viewer's instance transform; `placed_mesh` bakes any transform).
pub fn placed_instanced(raw: &[u8], chord: f64, edge_ratio: f64, workers: usize) -> R<Option<Instanced>> {
    match with_parts(raw, chord, edge_ratio, workers, instance_scene)? { None => Ok(None), Some(r) => r.map(Some) }
}

/// is `m` (rows) a rotation times a uniform scale, to rounding? Returns the scale
fn similarity(m: &[V; 3]) -> Option<f64> {
    let col = |j: usize| [m[0][j], m[1][j], m[2][j]];
    let (a, b, c) = (col(0), col(1), col(2));
    let s2 = dot(a, a);
    let tol = 1e-9 * s2;
    if !(s2 > 0.0) || (dot(b, b) - s2).abs() > tol || (dot(c, c) - s2).abs() > tol || dot(a, b).abs() > tol || dot(a, c).abs() > tol || dot(b, c).abs() > tol { return None; }
    Some(s2.sqrt())
}

/// reflect a part block in x (and reverse its winding: the same surface seen from the same side)
fn reflect(l: &mut meshio::kins2::PartLevel) {
    for p in &mut l.pos { p[0] = -p[0]; }
    for t in &mut l.tri { t.swap(1, 2); }
    for c in &mut l.nrm {
        for n in c.iter_mut() { n[0] = -n[0]; }
        c.swap(1, 2);
    }
}

fn instance_scene(p: Parts) -> R<Instanced> {
    use meshio::kins2::{Part, PartLevel, Placement, Scene};
    let Parts { st, im, parts, meshes, extras, index, chord, diag, off, workers } = p;
    let per = part_levels(&parts, &meshes, chord, diag, workers);
    // the distinct (part, mirrored) variants in order of first use, the placements, the tree's ranges and the face colours
    let mut variants: Vec<(usize, bool)> = vec![];
    let mut vindex: HashMap<(usize, bool), u32> = HashMap::new();
    let (mut insts, mut ranges, mut colors) = (vec![], vec![], vec![]);
    let (mut face0, mut t0, mut e0) = (0u32, 0usize, 0usize);
    let set_tris = |pi: usize| extras[pi].iter().map(|t| t.tri.len()).sum::<usize>();
    for i in &st.instances {
        let pi = index[&i.node];
        let mirror = i.xf.det() < 0.0;
        // M p = M' (-x, y, z) with M' = M with its first column negated
        let mut m = i.xf.r;
        if mirror { for row in &mut m { row[0] = -row[0]; } }
        if similarity(&m).is_none() { return Err(Error { at: UNLOCATED, msg: format!("the instance of product #{} is placed by a transform that is not a rotation times a uniform scale", i.node) }); }
        let v = *vindex.entry((pi, mirror)).or_insert_with(|| { variants.push((pi, mirror)); variants.len() as u32 - 1 });
        let (nf, ex) = (meshes[pi].1, &extras[pi]);
        insts.push(Placement { part: v, face0, m, t: sub(i.xf.t, off) });
        colors.extend(instance_colors(i, &parts[pi], ex, im));
        let (nt, ne) = (meshes[pi].0.tri.len() + set_tris(pi), meshes[pi].0.edges.len());
        ranges.push([t0, nt, e0, ne, face0 as usize, nf + ex.len()]);
        (t0, e0, face0) = (t0 + nt, e0 + ne, face0 + (nf + ex.len()) as u32);
    }
    // a level is kept when it has fewer triangles (over all instances) than the one before
    let mut keep: Vec<usize> = vec![];
    let mut last = usize::MAX;
    #[allow(clippy::needless_range_loop)] for k in 0..N {
        let total: usize = st.instances.iter().map(|i| { let pi = index[&i.node]; per[pi][k].0.tri.len() + set_tris(pi) }).sum();
        if total < last { last = total; keep.push(k); }
    }
    let mut errs = vec![0.0];
    for &k in &keep { errs.push(st.instances.iter().map(|i| per[index[&i.node]][k].0.err).fold(0.0, f64::max)); }
    let scene_parts: Vec<Part> = variants.iter().map(|&(pi, mirror)| {
        let (pm, nf) = (&meshes[pi].0, meshes[pi].1 as u32);
        let with_sets = |mut m: Mesh| {
            bake_sets(&mut m, &extras[pi], &Xf::ID, false, nf);
            let mut l = PartLevel { pos: m.pos, tri: m.tri, face: m.face, nrm: m.nrm };
            if mirror { reflect(&mut l); }
            l
        };
        let mut levels = vec![with_sets(Mesh { pos: pm.pos.clone(), tri: pm.tri.clone(), face: pm.face.clone(), nrm: pm.nrm.clone(), edges: vec![] })];
        for &k in &keep {
            let (l, nrm, _) = &per[pi][k];
            levels.push(with_sets(Mesh { pos: l.pos.clone(), tri: l.tri.clone(), face: l.tag.clone(), nrm: nrm.clone(), edges: vec![] }));
        }
        let mut edges = pm.edges.clone();
        if mirror { for e in &mut edges { for q in &mut e.pts { q[0] = -q[0]; } } }
        Part { levels, edges }
    }).collect();
    let scene = Scene { chord: chord * diag, errs, parts: scene_parts, insts, faces: face0, tree: tree_json(&st, &ranges), colors };
    Ok(Instanced { scene, diag, structure: st, parts: variants.len() })
}

/// append the instance `xf` of `pm` to `out`; `mirror`: reverse the winding; `nrows`: the normal transform
fn bake(out: &mut Mesh, pm: &Mesh, xf: &Xf, mirror: bool, nrows: &[V; 3], face0: u32) {
    let v0 = out.pos.len() as u32;
    out.pos.extend(pm.pos.iter().map(|&p| xf.apply(p)));
    for (t, &f) in pm.tri.iter().zip(&pm.face) {
        let t = t.map(|i| i + v0);
        out.tri.push(if mirror { [t[0], t[2], t[1]] } else { t });
        out.face.push(f + face0);
    }
    let nrm = |n: [f32; 3]| -> [f32; 3] { let v = unit(rot(nrows, n.map(|x| x as f64))); v.map(|x| x as f32) };
    for c in &pm.nrm {
        let c: Corner = [nrm(c[0]), nrm(c[1]), nrm(c[2])];
        out.nrm.push(if mirror { [c[0], c[2], c[1]] } else { c });
    }
    for e in &pm.edges { out.edges.push(MeshEdge { id: e.id, kind: e.kind, faces: e.faces.map(|f| if f == u32::MAX { f } else { f + face0 }), pts: e.pts.iter().map(|&p| xf.apply(p)).collect() }); }
}

/// append the triangulated sets, set k as face `face0 + k`, with their flat normals (`mirror`: reverse the winding)
fn bake_sets(out: &mut Mesh, sets: &[&crate::tessellated::TriSet], xf: &Xf, mirror: bool, face0: u32) {
    let with_nrm = out.nrm.len() == out.tri.len();
    for (k, s) in sets.iter().enumerate() {
        let v0 = out.pos.len() as u32;
        out.pos.extend(s.pos.iter().map(|&p| xf.apply(p)));
        for t in &s.tri {
            let t = t.map(|i| i + v0);
            let t = if mirror { [t[0], t[2], t[1]] } else { t };
            out.tri.push(t);
            out.face.push(face0 + k as u32);
            if with_nrm {
                let [a, b, c] = t.map(|i| out.pos[i as usize]);
                out.nrm.push([unit(cross(sub(b, a), sub(c, a))).map(|x| x as f32); 3]);
            }
        }
    }
}

fn json_str(o: &mut String, s: &str) {
    o.push('"');
    for c in s.chars() { match c { '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)), c => o.push(c) } }
    o.push('"');
}

/// The instance tree for the viewer as JSON: {"nodes": {name, inst, kids}, "instances": [{name, tri: [first, count],
/// edge: [first, count], face: [first, count]}]}: products, then the occurrences below them, each leaf instance with
/// its triangle, edge and face ranges of the placed mesh (`ranges`, one per instance).
fn tree_json(st: &Structure, ranges: &[[usize; 6]]) -> String {
    struct N { name: String, inst: Option<usize>, kids: Vec<usize>, product: Option<String> }
    let mut nodes = vec![N { name: "Model".into(), inst: None, kids: vec![], product: None }];
    let mut at: HashMap<(usize, u32), usize> = HashMap::new();
    let pname = |n: u32| st.names.get(&n).cloned().unwrap_or_else(|| if n == u32::MAX { "unplaced faces".into() } else { format!("#{n}") });
    let mut inst_names = vec![];
    for (k, i) in st.instances.iter().enumerate() {
        // the root product, then one level per occurrence
        let mut cur = *at.entry((0, i.root)).or_insert_with(|| { nodes.push(N { name: pname(i.root), inst: None, kids: vec![], product: Some(pname(i.root)) }); nodes.len() - 1 });
        if !nodes[0].kids.contains(&cur) { nodes[0].kids.push(cur); }
        for &o in &i.path {
            let next = match at.get(&(cur, o)) { Some(&x) => x, None => {
                let label = st.labels.get(&o).cloned().unwrap_or_else(|| format!("#{o}"));
                nodes.push(N { name: label, inst: None, kids: vec![], product: None });
                let x = nodes.len() - 1;
                nodes[cur].kids.push(x);
                at.insert((cur, o), x);
                x
            } };
            cur = next;
        }
        nodes[cur].inst = Some(k);
        // a leaf occurrence reads "label (product)"
        if !i.path.is_empty() { nodes[cur].name = format!("{} ({})", nodes[cur].name, pname(i.node)); nodes[cur].product = Some(pname(i.node)); }
        inst_names.push(nodes[cur].name.clone());
    }
    fn emit(n: usize, nodes: &[N], o: &mut String) {
        o.push_str("{\"name\":");
        json_str(o, &nodes[n].name);
        o.push_str(&format!(",\"inst\":{}", nodes[n].inst.map_or(-1, |x| x as i64)));
        if let Some(p) = &nodes[n].product { o.push_str(",\"props\":[[\"Product id\","); json_str(o, p); o.push_str("]]"); }
        o.push_str(",\"kids\":[");
        for (k, &c) in nodes[n].kids.iter().enumerate() { if k > 0 { o.push(','); } emit(c, nodes, o); }
        o.push_str("]}");
    }
    let mut o = String::from("{\"format\":\"step-assembly\",\"unit_to_mm\":1,\"warnings\":[");
    for (k, n) in st.notes.iter().enumerate() { if k > 0 { o.push(','); } json_str(&mut o, n); }
    o.push_str("],\"nodes\":");
    emit(0, &nodes, &mut o);
    o.push_str(",\"instances\":[");
    for (k, r) in ranges.iter().enumerate() {
        if k > 0 { o.push(','); }
        o.push_str("{\"name\":");
        json_str(&mut o, &inst_names[k]);
        o.push_str(&format!(",\"tri\":[{},{}],\"edge\":[{},{}],\"face\":[{},{}]}}", r[0], r[1], r[2], r[3], r[4], r[5]));
    }
    o.push_str("]}");
    o
}
