//! STEP (ISO 10303-21) exact B-rep import: geometry builders and a `Body` with shared edges and vertices.
//!
//! Import runs in phases: parse (parallel, see `p21`), vertex ids (sequential: first use fixes the id), edges and
//! faces (parallel per entity, results assembled in entity-id order so ids and floats do not depend on threads).
use crate::geom::*;
use crate::nurbs::*;
use crate::p21::*;
use crate::topo::*;
use std::borrow::Cow;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

const WORKERS: usize = 4;
/// `SURFACE_CURVE` chains deeper than this are cyclic or corrupt
const MAX_CURVE_DEPTH: u32 = 16;

// ------------------------------------------------------------------ model
/// STEP model access; points are mapped by (p - off) * sc, with sc = 1 / diag (the vertex box diagonal)
pub struct M { pub e: Model, pub sc: f64, pub off: V, pub diag: f64, /** the vertex-box diagonal in body units (1 when normalized) */ pub unit: f64 }
impl M {
    /// entity `id` as (kind, first-part arguments)
    pub fn kind(&self, id: u32) -> R<Cow<'_, str>> { Ok(self.e.kind(self.e.ent(id)?)) }
    /// point in normalized model units (centred, scaled to unit diagonal)
    pub fn pt(&self, id: u32) -> R<V> {
        let c = self.e.args(id)?.list(1)?;
        Ok([(c.num(0)? - self.off[0]) * self.sc, (c.num(1)? - self.off[1]) * self.sc, (c.num(2)? - self.off[2]) * self.sc])
    }
    pub fn dir(&self, id: u32) -> R<V> { let c = self.e.args(id)?.list(1)?; Ok(unit([c.num(0)?, c.num(1)?, c.num(2)?])) }
    pub fn vertex(&self, id: u32) -> R<V> { self.pt(self.e.args(id)?.rf(1)?) }
    /// AXIS2_PLACEMENT_3D -> (origin, x, y, z)
    pub fn ax2(&self, id: u32) -> R<(V, V, V, V)> {
        let a = self.e.args(id)?;
        let o = self.pt(a.rf(1)?)?;
        let z = match a.opt_ref(2)? { Some(r) => self.dir(r)?, None => [0.0, 0.0, 1.0] };
        let xr = match a.opt_ref(3)? { Some(r) => self.dir(r)?, None if z[0].abs() < 0.9 => [1.0, 0.0, 0.0], None => [0.0, 1.0, 0.0] };
        let x = unit(sub(xr, mulv(z, dot(xr, z))));
        Ok((o, x, cross(z, x), z))
    }
}
/// knot vector from multiplicities and distinct knots
pub fn expand(mults: Args, knots: Args) -> R<Vec<f64>> {
    let mut k = vec![];
    for (m, v) in mults.nums()?.into_iter().zip(knots.nums()?) { k.extend(std::iter::repeat(v).take(m as usize)); }
    Ok(k)
}

pub fn curve(m: &M, id: u32) -> R<Option<Box<dyn Crv>>> { curve_at(m, id, 0) }

fn curve_at(m: &M, id: u32, depth: u32) -> R<Option<Box<dyn Crv>>> {
    let e = m.e.ent(id)?;
    let a = m.e.args_of(e);
    Ok(match m.e.kind(e).as_ref() {
        "LINE" => { let va = m.e.args(a.rf(2)?)?; Some(Box::new(LineC { o: m.pt(a.rf(1)?)?, d: mulv(m.dir(va.rf(1)?)?, va.num(2)? * m.sc) })) }
        "CIRCLE" => { let (c, x, y, _) = m.ax2(a.rf(1)?)?; let r = a.num(2)? * m.sc; Some(Box::new(ConicC { c, x, y, a: r, b: r })) }
        "ELLIPSE" => { let (c, x, y, _) = m.ax2(a.rf(1)?)?; Some(Box::new(ConicC { c, x, y, a: a.num(2)? * m.sc, b: a.num(3)? * m.sc })) }
        "SURFACE_CURVE" | "SEAM_CURVE" if depth < MAX_CURVE_DEPTH => curve_at(m, a.rf(1)?, depth + 1)?,
        "B_SPLINE_CURVE_WITH_KNOTS" | "RATIONAL_B_SPLINE_CURVE_WITH_KNOTS" => {
            let (deg, pts, mults, knots) = match m.e.part(id, "B_SPLINE_CURVE")? {
                Some(b) => { let Some(kk) = m.e.part(id, "B_SPLINE_CURVE_WITH_KNOTS")? else { return Ok(None) }; (b.num(0)?, b.list(1)?, kk.list(0)?, kk.list(1)?) }
                None => (a.num(1)?, a.list(2)?, a.list(6)?, a.list(7)?),
            };
            let w = match m.e.part(id, "RATIONAL_B_SPLINE_CURVE")? { Some(r) => r.list(0)?.nums()?, None => vec![1.0; pts.len()] };
            let cp = pts.refs()?.into_iter().zip(&w).map(|(p, w)| { let q = m.pt(p)?; Ok([q[0] * w, q[1] * w, q[2] * w, *w]) }).collect::<R<_>>()?;
            // degrees above MAXP are reported as unsupported
            if deg as usize > MAXP { return Ok(None); }
            Some(Box::new(BspC { p: deg as usize, k: expand(mults, knots)?, cp }))
        }
        _ => None,
    })
}

/// face surface; `pts` (boundary samples) bound the infinite analytic surfaces
pub fn surface(m: &M, id: u32, pts: &[V]) -> R<Option<(Box<dyn Surf>, &'static str)>> {
    // margins scale with the model: 5% of its vertex-box diagonal, in the body's units
    let scale = m.unit;
    let margin = 0.05 * scale;
    let e = m.e.ent(id)?;
    let a = m.e.args_of(e);
    let range = |o: V, z: V| pts.iter().map(|p| dot(sub(*p, o), z)).fold((f64::MAX, f64::MIN), |(l, h), t| (l.min(t), h.max(t)));
    let unitz = |r: f64, h: f64| Box::new(Cyl { r, h, x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0] }) as Box<dyn Surf>;
    let placed = |s: Box<dyn Surf>, x: V, y: V, z: V, t: V| Box::new(Moved { s, r: frame(x, y, z), t }) as Box<dyn Surf>;
    Ok(Some(match m.e.kind(e).as_ref() {
        "PLANE" => {
            let (o, x, y, _) = m.ax2(a.rf(1)?)?;
            let ((ux, vx), (uy, vy)) = (range(o, x), range(o, y));
            let c = addv(o, addv(mulv(x, (ux + vx) / 2.0), mulv(y, (uy + vy) / 2.0)));
            (Box::new(Plane { o: c, a: x, b: y, ext: 0.5 * (vx - ux).max(vy - uy) + margin }), "plane")
        }
        "CYLINDRICAL_SURFACE" => {
            let (o, x, y, z) = m.ax2(a.rf(1)?)?;
            let (lo, hi) = range(o, z);
            (placed(unitz(a.num(2)? * m.sc, (hi - lo) / 2.0 + margin), x, y, z, addv(o, mulv(z, (lo + hi) / 2.0))), "cylinder")
        }
        "CONICAL_SURFACE" => {
            let (o, x, y, z) = m.ax2(a.rf(1)?)?;
            let (r, t) = (a.num(2)? * m.sc, a.num(3)?.tan());
            if t.abs() < 1e-12 { return Ok(None); }
            let apex = sub(o, mulv(z, r / t));
            let (lo, hi) = range(apex, z);
            // a range reaching the apex ends there exactly: the apex is a pole of the parametrization (`Cone::poles`)
            let (v0, v1) = if t > 0.0 { ((lo - margin).max(0.0), hi + margin) } else { (lo - margin, (hi + margin).min(0.0)) };
            (placed(Box::new(Cone { t, v0, v1 }), x, y, z, apex), "cone")
        }
        "SPHERICAL_SURFACE" => { let (o, x, y, z) = m.ax2(a.rf(1)?)?; (placed(Box::new(Sphere { r: a.num(2)? * m.sc }), x, y, z, o), "sphere") }
        "TOROIDAL_SURFACE" => { let (o, x, y, z) = m.ax2(a.rf(1)?)?; (placed(Box::new(Torus { big: a.num(2)? * m.sc, r: a.num(3)? * m.sc }), x, y, z, o), "torus") }
        "B_SPLINE_SURFACE_WITH_KNOTS" | "RATIONAL_B_SPLINE_SURFACE_WITH_KNOTS" => {
            let (pu, pv, rows, ku, kv) = match m.e.part(id, "B_SPLINE_SURFACE")? {
                Some(b) => { let Some(kk) = m.e.part(id, "B_SPLINE_SURFACE_WITH_KNOTS")? else { return Ok(None) }; (b.num(0)?, b.num(1)?, b.list(2)?, expand(kk.list(0)?, kk.list(2)?)?, expand(kk.list(1)?, kk.list(3)?)?) }
                None => (a.num(1)?, a.num(2)?, a.list(3)?, expand(a.list(8)?, a.list(10)?)?, expand(a.list(9)?, a.list(11)?)?),
            };
            if pu as usize > MAXP || pv as usize > MAXP { return Ok(None); }
            let w: Option<Vec<Vec<f64>>> = match m.e.part(id, "RATIONAL_B_SPLINE_SURFACE")? {
                Some(r) => { let g = r.list(0)?; Some((0..g.len()).map(|i| g.list(i)?.nums()).collect::<R<_>>()?) }
                None => None,
            };
            let mut cp = vec![];
            for i in 0..rows.len() {
                let row = rows.list(i)?;
                let mut out = vec![];
                for (j, p) in row.refs()?.into_iter().enumerate() {
                    let q = m.pt(p)?;
                    let ww = match &w { None => 1.0, Some(w) => *w.get(i).and_then(|r| r.get(j)).ok_or(Error { at: UNLOCATED, msg: "weight grid smaller than control grid".into() })? };
                    out.push([q[0] * ww, q[1] * ww, q[2] * ww, ww]);
                }
                cp.push(out);
            }
            (Box::new(BspS { pu: pu as usize, pv: pv as usize, ku, kv, cp }), "bspline")
        }
        "SURFACE_OF_LINEAR_EXTRUSION" => {
            let Some(c) = curve(m, a.rf(1)?)? else { return Ok(None) };
            let va = m.e.args(a.rf(2)?)?;
            let d = mulv(m.dir(va.rf(1)?)?, va.num(2)? * m.sc);
            let (o, l, du) = (c.ev(c.range().0).0, norm(d), unit(d));
            let (lo, hi) = range(o, du);
            // u: profile parameters of the boundary samples (projected along d), unless the profile is periodic
            let (u0, u1) = if c.periodic() { c.range() } else {
                let (tl, th) = pts.iter().map(|p| t_of(c.as_ref(), sub(*p, mulv(du, dot(sub(*p, o), du))))).fold((f64::MAX, f64::MIN), |(l, h), t| (l.min(t), h.max(t)));
                let (r0, r1) = c.range();
                let pad = 0.05 * (th - tl).max(1e-6);
                ((tl - pad).max(r0), (th + pad).min(r1))
            };
            (Box::new(ExtrS { c, d, u0, u1, v0: (lo - margin) / l, v1: (hi + margin) / l }), "extrusion")
        }
        "SURFACE_OF_REVOLUTION" => {
            let Some(c) = curve(m, a.rf(1)?)? else { return Ok(None) };
            let ax = m.e.args(a.rf(2)?)?;
            (Box::new(RevS { c, a: m.pt(ax.rf(1)?)?, z: m.dir(ax.rf(2)?)? }), "revolution")
        }
        _ => return Ok(None),
    }))
}

// ------------------------------------------------------------------ import
/// result of importing one STEP file
pub struct Import { pub body: Body, pub diag: f64, pub unsupported: HashMap<String, usize> }

/// `LENGTH_MEASURE(x)` of the first `UNCERTAINTY_MEASURE_WITH_UNIT` in the file, if any
fn model_tolerance(e: &Model) -> Option<f64> {
    let first = e.ents().iter().filter(|x| x.ty == UNCERTAINTY).min_by_key(|x| x.at)?;
    let (ty, v) = e.args_of(first).typed(0).ok()?;
    if ty == LENGTH_MEASURE { v.num(0).ok() } else { None }
}

/// bounding box of the vertex points
fn vertex_box(e: &Model) -> R<(V, V)> {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for ent in e.ents().iter().filter(|x| x.ty == VERTEX_POINT) {
        let c = e.args(e.args_of(ent).rf(1)?).and_then(|p| p.list(1)).map_err(|x| x.located(ent.at as usize))?;
        for k in 0..3 { let v = c.num(k).map_err(|x| x.located(ent.at as usize))?; lo[k] = lo[k].min(v); hi[k] = hi[k].max(v); }
    }
    Ok((lo, hi))
}

/// edge geometry computed per EDGE_CURVE: curve and the parameters at its start and end vertex
struct EdgeBuild { curve: Option<Box<dyn Crv>>, t: [f64; 2], missing: Option<String> }

fn build_edge(m: &M, a: Args, p: [V; 2]) -> R<EdgeBuild> {
    let cid = a.rf(3)?;
    let curve = curve(m, cid)?;
    let missing = if curve.is_none() { Some(format!("curve {}", m.kind(cid)?)) } else { None };
    let same = a.get(4).map(|_| a.is_enum(4, T))?;
    // parameters at the edge's start and end vertex, in edge direction (v0 -> v1)
    let t = curve.as_ref().map_or([0.0, 0.0], |c| {
        let (mut t0, mut t1) = (t_of(c.as_ref(), p[0]), t_of(c.as_ref(), p[1]));
        if c.periodic() {
            // the edge runs along the curve when same_sense, else against it; full circles when v0 == v1
            if same { while t1 <= t0 + 1e-12 { t1 += 2.0 * PI; } } else { while t0 <= t1 + 1e-12 { t0 += 2.0 * PI; } }
        }
        [t0, t1]
    });
    Ok(EdgeBuild { curve, t, missing })
}

/// face geometry computed per ADVANCED_FACE: loops of (edge, along-edge) pairs in loop direction, and the surface
struct FaceBuild { sense: bool, loops: Vec<Vec<(Id<Edge>, bool)>>, surface: Option<Box<dyn Surf>>, missing: Option<String> }

fn build_face(m: &M, b: &Body, emap: &[Option<Id<Edge>>], a: Args) -> R<FaceBuild> {
    let (mut loops, mut samples) = (vec![], vec![]);
    for bound in a.list(1)?.refs()? {
        let ba = m.e.args(bound)?;
        let la = m.e.args(ba.rf(1)?)?;
        let Some(oes) = la.try_list(1)? else { continue }; // VERTEX_LOOP: point bound (apex), no coedges
        let mut ces = vec![];
        for oe in oes.refs()? {
            let oa = m.e.args(oe)?;
            let eid = m.e.slot(oa.rf(3)?).and_then(|s| emap[s]).ok_or(Error { at: UNLOCATED, msg: "oriented edge does not refer to an edge curve".into() })?;
            ces.push((eid, oa.get(4).map(|_| oa.is_enum(4, T))?));
        }
        if !ba.get(2).map(|_| ba.is_enum(2, T))? { ces.reverse(); for c in ces.iter_mut() { c.1 = !c.1; } }
        for &(e, _) in &ces {
            let ed = b.edges.get(e);
            samples.push(b.vertices.get(ed.v[0]).p);
            if let Some(c) = &ed.curve { samples.extend((1..8).map(|k| c.ev(ed.t[0] + (ed.t[1] - ed.t[0]) * k as f64 / 8.0).0)); }
        }
        loops.push(ces);
    }
    let sid = a.rf(2)?;
    let surface = surface(m, sid, &samples)?.map(|s| s.0);
    let missing = if surface.is_none() { Some(format!("surface {}", m.kind(sid)?)) } else { None };
    Ok(FaceBuild { sense: a.get(3).map(|_| a.is_enum(3, T))?, loops, surface, missing })
}

/// Import all B-rep faces of a STEP file into one `Body`. Coordinates are normalized to a unit model diagonal
/// (`diag` gives the scale back to model units); edges and vertices shared by faces are shared in the body.
pub fn import(path: &str) -> std::io::Result<Import> { import_with(path, WORKERS) }

pub fn import_with(path: &str, workers: usize) -> std::io::Result<Import> {
    let raw = std::fs::read(path)?;
    from_bytes(&raw, workers).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// parse a STEP file and normalize it: the model and the model tolerance (model units)
pub fn model(raw: &[u8], workers: usize) -> R<(M, f64)> {
    let e = parse(raw, workers)?;
    let (lo, hi) = vertex_box(&e)?;
    let diag = norm(sub(hi, lo)).max(1e-9);
    let tol = model_tolerance(&e).unwrap_or(1e-6);
    Ok((M { e, sc: 1.0 / diag, off: mulv(addv(lo, hi), 0.5), diag, unit: 1.0 }, tol))
}

/// coordinates of an imported body: normalized (centred, unit vertex-box diagonal; `Import::diag` scales back) or as
/// written in the file (model units)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Units { Normalized, Model }

/// the first quoted string of the instance at byte offset `at` (the parser keeps no string values)
fn first_string(raw: &[u8], at: usize) -> Option<String> {
    let i = at + raw[at..].iter().position(|&c| c == b'\'')? + 1;
    let j = i + raw[i..].iter().position(|&c| c == b'\'')?;
    Some(String::from_utf8_lossy(&raw[i..j]).into_owned())
}

/// The ADVANCED_FACE ids of one product of an assembly, by its PRODUCT id (the first string, e.g. "P-100"): the
/// product's definitions up to its SHAPE_DEFINITION_REPRESENTATION, that shape representation, the representations
/// related to it that are no product's own shape (its B-rep), and every face these reach. Faces are in the part's
/// own coordinates. An unknown id is an error listing the products in the file.
pub fn product_faces(raw: &[u8], e: &Model, id: &str) -> R<Vec<u32>> {
    let ty = |n: &str| e.ty(n).unwrap_or(u32::MAX - 1);
    let (product, sdr) = (ty("PRODUCT"), ty("SHAPE_DEFINITION_REPRESENTATION"));
    let ents = e.ents();
    let products: Vec<(u32, String)> = ents.iter().filter(|x| x.ty == product).filter_map(|x| Some((x.id, first_string(raw, x.at as usize)?))).collect();
    let Some(&(pid, _)) = products.iter().find(|(_, n)| n == id) else {
        let mut names: Vec<&str> = products.iter().map(|(_, n)| n.as_str()).collect();
        names.sort();
        return Err(Error { at: UNLOCATED, msg: format!("no product `{id}`; the file has {}", names.join(", ")) });
    };
    // who refers to whom
    let mut parents: HashMap<u32, Vec<u32>> = HashMap::new();
    for x in ents { for r in e.refs_of(x) { parents.entry(r).or_default().push(x.id); } }
    let up = |ids: &[u32], name: &str| -> Vec<u32> { let t = ty(name); ids.iter().flat_map(|i| parents.get(i).into_iter().flatten()).copied().filter(|p| e.ent(*p).map_or(false, |x| x.ty == t)).collect() };
    let pdf = up(&[pid], "PRODUCT_DEFINITION_FORMATION");
    let pdf = if pdf.is_empty() { up(&[pid], "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE") } else { pdf };
    let pd = up(&pdf, "PRODUCT_DEFINITION");
    let pds = up(&pd, "PRODUCT_DEFINITION_SHAPE");
    let sdrs = up(&pds, "SHAPE_DEFINITION_REPRESENTATION");
    let own: Vec<u32> = sdrs.iter().filter_map(|&s| e.args(s).ok()?.rf(1).ok()).collect();
    // every product's own shape representation: a relationship leading there is an assembly placement, not followed
    let shapes: std::collections::HashSet<u32> = ents.iter().filter(|x| x.ty == sdr).filter_map(|x| e.args_of(x).rf(1).ok()).collect();
    let mut reps = own.clone();
    for &r in &own {
        for &rel in parents.get(&r).into_iter().flatten() {
            if !e.kind(e.ent(rel)?).contains("RELATIONSHIP") { continue; }
            for o in e.refs_of(e.ent(rel)?) { if o != r && !shapes.contains(&o) && e.kind(e.ent(o)?).contains("REPRESENTATION") && !reps.contains(&o) { reps.push(o); } }
        }
    }
    // faces reached from the representations (not through other representations or relationships)
    let (mut faces, mut seen, mut todo) = (vec![], std::collections::HashSet::new(), reps.clone());
    while let Some(i) = todo.pop() {
        if !seen.insert(i) { continue; }
        let x = e.ent(i)?;
        if x.ty == ADVANCED_FACE { faces.push(i); continue; }
        for r in e.refs_of(x) { if !seen.contains(&r) && !shapes.contains(&r) { todo.push(r); } }
    }
    faces.sort_unstable();
    Ok(faces)
}

/// import from the bytes of a STEP file, normalized; malformed input is an `Error` with the byte offset
pub fn from_bytes(raw: &[u8], workers: usize) -> R<Import> { from_bytes_in(raw, workers, Units::Normalized) }
/// `from_bytes` with the choice of coordinates
pub fn from_bytes_in(raw: &[u8], workers: usize, units: Units) -> R<Import> { from_bytes_part(raw, workers, units, None) }
/// `from_bytes_in` restricted to the faces of one product of an assembly (`product_faces`), when `part` is given
pub fn from_bytes_part(raw: &[u8], workers: usize, units: Units, part: Option<&str>) -> R<Import> {
    let (mut m, model_tol) = model(raw, workers)?;
    let only: Option<std::collections::HashSet<u32>> = match part { Some(id) => Some(product_faces(raw, &m.e, id)?.into_iter().collect()), None => None };
    if units == Units::Model { m.sc = 1.0; m.off = [0.0; 3]; m.unit = m.diag; }
    let diag = m.diag;
    let mut b = Body { tol: if units == Units::Model { model_tol } else { model_tol / diag }, ..Default::default() };
    let mut unsupported: HashMap<String, usize> = HashMap::new();
    let ents = m.e.ents();
    let located = |x: Error, ent: &Ent| x.located(ent.at as usize);
    let of_ty = |ty: u32| ents.iter().enumerate().filter(move |(_, x)| x.ty == ty).collect::<Vec<_>>();
    // vertices: ids follow first use by the edges (start vertex before end vertex)
    let (edges, mut vmap) = (of_ty(EDGE_CURVE), vec![None; ents.len()]);
    let mut ends = Vec::with_capacity(edges.len());
    for &(_, ent) in &edges {
        let a = m.e.args_of(ent);
        let mut vid = |r: u32| -> R<Id<Vertex>> {
            let s = m.e.slot(r).ok_or(Error { at: UNLOCATED, msg: format!("reference to missing entity #{r}") })?;
            if vmap[s].is_none() { vmap[s] = Some(b.vertices.push(Vertex { p: m.vertex(r)?, tol: b.tol })); }
            Ok(vmap[s].unwrap())
        };
        let v0 = vid(a.rf(1).map_err(|x| located(x, ent))?).map_err(|x| located(x, ent))?;
        ends.push([v0, vid(a.rf(2).map_err(|x| located(x, ent))?).map_err(|x| located(x, ent))?]);
    }
    // edges (shared by every face that uses them)
    let built = map(edges.len(), workers, |i| {
        let p = ends[i].map(|v| b.vertices.get(v).p);
        build_edge(&m, m.e.args_of(edges[i].1), p).map_err(|x| located(x, edges[i].1))
    });
    let mut emap: Vec<Option<Id<Edge>>> = vec![None; ents.len()];
    for (((slot, ent), v), eb) in edges.into_iter().zip(ends).zip(built) {
        let eb = eb?;
        if let Some(k) = eb.missing { *unsupported.entry(k).or_default() += 1; }
        emap[slot] = Some(b.edges.push(Edge { curve: eb.curve.map(Arc::from), v, t: eb.t, tol: b.tol, origin: Origin { op: 0, src: ent.id } }));
    }
    // faces with loops of coedges
    let faces: Vec<_> = of_ty(ADVANCED_FACE).into_iter().filter(|(_, x)| only.as_ref().map_or(true, |o| o.contains(&x.id))).collect();
    let built = map(faces.len(), workers, |i| build_face(&m, &b, &emap, m.e.args_of(faces[i].1)).map_err(|x| located(x, faces[i].1)));
    let mut fmap: Vec<Option<Id<Face>>> = vec![None; ents.len()];
    for ((slot, ent), fb) in faces.into_iter().zip(built) {
        let fb = fb?;
        let mut loops = vec![];
        for ces in fb.loops {
            let coedges = ces.into_iter().map(|(edge, sense)| b.coedges.push(Coedge { edge, sense })).collect();
            loops.push(b.loops.push(Loop { coedges }));
        }
        match (fb.surface, fb.missing) {
            (Some(s), _) => fmap[slot] = Some(b.faces.push(Face { surface: Arc::from(s), sense: fb.sense, loops, tol: b.tol, origin: Origin { op: 0, src: ent.id } })),
            (None, k) => *unsupported.entry(k.unwrap_or_default()).or_default() += 1,
        }
    }
    // shells
    for ent in ents.iter().filter(|x| x.ty == CLOSED_SHELL || x.ty == OPEN_SHELL) {
        let faces = m.e.args_of(ent).list(1).and_then(|l| l.refs()).map_err(|x| located(x, ent))?;
        let faces = faces.into_iter().filter_map(|f| m.e.slot(f).and_then(|s| fmap[s])).collect();
        let faces: Vec<Id<Face>> = faces;
        if faces.is_empty() && only.is_some() { continue; }
        b.shells.push(Shell { faces, closed: ent.ty == CLOSED_SHELL });
    }
    Ok(Import { body: b, diag, unsupported })
}
