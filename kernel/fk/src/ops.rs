//! The op table: every callable name, its signature and its pure implementation.
//!
//! Adding an op is one `OpDef` entry in `OPS` (name, positional count, parameters, result kind, function). The
//! lowering checks calls against the signature, so `run` only sees well-kinded arguments in parameter order.
use crate::lang::ast::BinOp;
use crate::sketch::{self, Sketch};
use crate::units::Dim;
use crate::value::{Failure, Kind, MeshInfo, Value};
use brep::boolean::{boolean_many_with, Op};
use brep::geom::V;
use brep::tess::{open_edges, tessellate, Opts};
use brep::topo::{Body, Face, Id};
use std::sync::Arc;

pub struct Fail { pub code: &'static str, pub message: String }
pub type R<T = Value> = Result<T, Fail>;
pub fn fail<T>(code: &'static str, message: impl Into<String>) -> R<T> { Err(Fail { code, message: message.into() }) }
impl Fail { pub fn into_value(self) -> Value { Value::Err(Arc::new(Failure { code: self.code, message: self.message, poisoned: false })) } }

/// Parameter kinds accepted by an op. Numbers and vectors carry the dimension they expect (`Dim::ANY`: every one).
#[derive(Clone, Copy, Debug)]
pub enum PK { Num(Dim), Vec(usize, Dim), /** list of 2D points (lengths) */ Points, Str, Solid, Mesh, Edges, Faces, Sketch,
    /** edges or faces */ Sel, /** a solid or a sketch */ Shape, /** a sketch or a list of sketches */ Sketches, /** a solid or a list of solids */ Tools }
impl PK {
    pub fn name(self) -> String {
        match self {
            PK::Num(d) => d.name(), PK::Vec(n, Dim::NONE) => format!("vec{n}"), PK::Vec(n, Dim::ANY) => format!("vec{n} of numbers"), PK::Vec(n, d) => format!("vec{n} of {d}"),
            PK::Points => "list of 2D points".into(), PK::Str => "string".into(), PK::Solid => "solid".into(), PK::Mesh => "mesh".into(), PK::Edges => "edges".into(),
            PK::Faces => "faces".into(), PK::Sketch => "sketch".into(), PK::Sel => "edges or faces".into(), PK::Shape => "solid or sketch".into(),
            PK::Sketches => "sketch or list of sketches".into(), PK::Tools => "solid or list of solids".into(),
        }
    }
    /// `None`: the wrong kind of value; `Some(false)`: the right kind with the wrong dimension.
    fn fit(self, k: &Kind) -> Option<bool> {
        let num = |k: &Kind, d: Dim| match k { Kind::Num(x) => Some(x.fits(d)), _ => None };
        match (self, k) {
            (PK::Num(d), k) => num(k, d),
            (PK::Vec(n, d), Kind::List(e, m)) if n == *m => num(e, d),
            (PK::Points, Kind::List(e, _)) => match &**e { Kind::List(p, 2) => num(p, Dim::LEN), Kind::Any => Some(true), _ => None },
            (PK::Str, Kind::Str) | (PK::Solid, Kind::Solid) | (PK::Mesh, Kind::Mesh) | (PK::Edges, Kind::Edges) | (PK::Faces, Kind::Faces) | (PK::Sketch, Kind::Sketch)
            | (PK::Sel, Kind::Edges | Kind::Faces) | (PK::Shape, Kind::Solid | Kind::Sketch) | (PK::Sketches, Kind::Sketch) | (PK::Tools, Kind::Solid) => Some(true),
            (PK::Tools, Kind::List(e, _)) => matches!(**e, Kind::Solid | Kind::Any).then_some(true),
            (PK::Sketches, Kind::List(e, _)) => matches!(**e, Kind::Sketch | Kind::Any).then_some(true),
            _ => None,
        }
    }
    pub fn accepts(self, k: &Kind) -> bool { self.fit(k) == Some(true) }
    /// a typical argument kind (to state an op's result kind in its signature)
    fn typical(self) -> Kind {
        let d = |d: Dim| if d == Dim::ANY { Dim::NONE } else { d };
        match self {
            PK::Num(x) => Kind::Num(d(x)), PK::Vec(n, x) => Kind::List(Box::new(Kind::Num(d(x))), n), PK::Points => Kind::List(Box::new(Kind::List(Box::new(Kind::LEN), 2)), 3),
            PK::Str => Kind::Str, PK::Solid | PK::Shape | PK::Tools => Kind::Solid, PK::Mesh => Kind::Mesh, PK::Edges | PK::Sel => Kind::Edges, PK::Faces => Kind::Faces,
            PK::Sketch | PK::Sketches => Kind::Sketch,
        }
    }
    /// Why `k` is refused: a unit error (right kind, wrong dimension) or a type error.
    pub fn mismatch_code(self, k: &Kind) -> &'static str { if self.fit(k) == Some(false) { "E_UNIT" } else { "E_TYPE" } }
}
pub enum Def { Req, Num(f64), Str(&'static str), Vec(V), Vec2([f64; 2]) }
pub struct Param { pub name: &'static str, pub kind: PK, pub def: Def }
pub struct OpDef {
    pub name: &'static str,
    /// how many leading parameters may be passed positionally (the rest only as `name: value`)
    pub npos: usize,
    pub params: &'static [Param],
    /// result kind from the argument kinds (dimensions of the result follow those of the arguments)
    pub ret: fn(&[Kind]) -> Result<Kind, String>,
    /// pure scalar op: evaluated at lowering when all arguments are constants
    pub fold: bool,
    pub run: fn(&Args) -> R,
}
impl OpDef {
    /// `name(a: number, b: vec3 = [0, 0, 0])`
    pub fn signature(&self) -> String {
        let ps: Vec<String> = self.params.iter().map(|p| match &p.def {
            Def::Req => format!("{}: {}", p.name, p.kind.name()),
            Def::Num(x) => format!("{}: {} = {x}", p.name, p.kind.name()),
            Def::Str(s) => format!("{}: {} = \"{s}\"", p.name, p.kind.name()),
            Def::Vec(v) => format!("{}: {} = [{}, {}, {}]", p.name, p.kind.name(), v[0], v[1], v[2]),
            Def::Vec2(v) => format!("{}: {} = [{}, {}]", p.name, p.kind.name(), v[0], v[1]),
        }).collect();
        let ret = (self.ret)(&self.params.iter().map(|p| p.kind.typical()).collect::<Vec<_>>()).map_or(String::new(), |k| format!(" -> {k}"));
        format!("{}({}){ret}", self.name, ps.join(", "))
    }
}
impl Def {
    pub fn value(&self) -> Option<Value> {
        match self { Def::Req => None, Def::Num(x) => Some(Value::Num(*x)), Def::Str(s) => Some(Value::Str((*s).into())), Def::Vec(v) => Some(Value::List(v.iter().map(|x| Value::Num(*x)).collect())), Def::Vec2(v) => Some(Value::List(v.iter().map(|x| Value::Num(*x)).collect())) }
    }
}

/// Arguments of one op call in parameter order (defaults filled in), plus the worker budget for this op.
pub struct Args<'a> { pub v: &'a [Arc<Value>], pub workers: usize, pub faces: &'a brep::face_cache::FaceCache }
impl Args<'_> {
    fn bad<T>(&self, i: usize, want: &str) -> R<T> { fail("E_TYPE", format!("argument {i}: expected {want}")) }
    pub(crate) fn num(&self, i: usize) -> R<f64> { match self.v.get(i).map(|a| &**a) { Some(Value::Num(x)) => Ok(*x), _ => self.bad(i, "number") } }
    pub(crate) fn vec3(&self, i: usize) -> R<V> { match self.v.get(i).and_then(|a| a.vec3()) { Some(v) => Ok(v), None => self.bad(i, "vec3") } }
    pub(crate) fn vec2(&self, i: usize) -> R<[f64; 2]> { match self.v.get(i).and_then(|a| a.vec2()) { Some(v) => Ok(v), None => self.bad(i, "vec2") } }
    /// a list of 2D points
    pub(crate) fn points(&self, i: usize) -> R<Vec<[f64; 2]>> {
        match self.v.get(i).map(|a| &**a) { Some(Value::List(l)) => l.iter().map(|p| p.vec2().ok_or(())).collect::<Result<_, _>>().or_else(|_| self.bad(i, "list of 2D points")), _ => self.bad(i, "list of 2D points") }
    }
    pub(crate) fn str(&self, i: usize) -> R<&str> { match self.v.get(i).map(|a| &**a) { Some(Value::Str(s)) => Ok(s), _ => self.bad(i, "string") } }
    fn solid(&self, i: usize) -> R<&Arc<Body>> { match self.v.get(i).map(|a| &**a) { Some(Value::Solid(b)) => Ok(b), _ => self.bad(i, "solid") } }
    fn edges(&self, i: usize) -> R<&Arc<crate::select::EdgeSel>> { match self.v.get(i).map(|a| &**a) { Some(Value::Edges(e)) => Ok(e), _ => self.bad(i, "edges") } }
    fn faces(&self, i: usize) -> R<&Arc<crate::select::FaceSel>> { match self.v.get(i).map(|a| &**a) { Some(Value::Faces(e)) => Ok(e), _ => self.bad(i, "faces") } }
    pub(crate) fn sketch(&self, i: usize) -> R<&Arc<Sketch>> { match self.v.get(i).map(|a| &**a) { Some(Value::Sketch(s)) => Ok(s), _ => self.bad(i, "sketch") } }
    /// a sketch or a list of sketches
    pub(crate) fn sketches(&self, i: usize) -> R<Vec<Arc<Sketch>>> {
        match self.v.get(i).map(|a| &**a) {
            Some(Value::Sketch(s)) => Ok(vec![s.clone()]),
            Some(Value::List(l)) => l.iter().map(|x| match x { Value::Sketch(s) => Ok(s.clone()), _ => self.bad(i, "list of sketches") }).collect(),
            _ => self.bad(i, "sketch or list of sketches"),
        }
    }
    fn mesh(&self, i: usize) -> R<&Arc<MeshInfo>> { match self.v.get(i).map(|a| &**a) { Some(Value::Mesh(m)) => Ok(m), _ => self.bad(i, "mesh") } }
    fn tools(&self, i: usize) -> R<Vec<Arc<Body>>> {
        match self.v.get(i).map(|a| &**a) {
            Some(Value::Solid(b)) => Ok(vec![b.clone()]),
            Some(Value::List(l)) => l.iter().map(|x| match x { Value::Solid(b) => Ok(b.clone()), _ => self.bad(i, "list of solids") }).collect(),
            _ => self.bad(i, "solid or list of solids"),
        }
    }
}

const X: V = [1.0, 0.0, 0.0];
const Y: V = [0.0, 1.0, 0.0];
const Z: V = [0.0, 0.0, 1.0];
const ORIGIN: Def = Def::Vec([0.0; 3]);

const fn p(name: &'static str, kind: PK, def: Def) -> Param { Param { name, kind, def } }
const fn num(name: &'static str, d: Dim) -> Param { p(name, PK::Num(d), Def::Req) }
const fn len(name: &'static str) -> Param { num(name, Dim::LEN) }
const fn ang(name: &'static str) -> Param { num(name, Dim::ANG) }
const fn plain(name: &'static str) -> Param { num(name, Dim::NONE) }
const fn any(name: &'static str) -> Param { num(name, Dim::ANY) }
const fn point(name: &'static str, def: Def) -> Param { p(name, PK::Vec(3, Dim::LEN), def) }
const fn point2(name: &'static str, def: Def) -> Param { p(name, PK::Vec(2, Dim::LEN), def) }
const fn dir3(name: &'static str, def: Def) -> Param { p(name, PK::Vec(3, Dim::NONE), def) }
const fn sketch(name: &'static str) -> Param { p(name, PK::Sketch, Def::Req) }
const fn solid(name: &'static str) -> Param { p(name, PK::Solid, Def::Req) }
const fn tools(name: &'static str) -> Param { p(name, PK::Tools, Def::Req) }

pub(crate) fn positive(name: &str, x: f64) -> R<f64> { if x > 0.0 && x.is_finite() { Ok(x) } else { fail("E_PARAM", format!("`{name}` must be positive, got {x}")) } }

fn op_box(a: &Args) -> R {
    let h = [positive("x", a.num(0)?)? / 2.0, positive("y", a.num(1)?)? / 2.0, positive("z", a.num(2)?)? / 2.0];
    Ok(Value::Solid(Arc::new(brep::make::block(a.vec3(3)?, h))))
}
/// frame (x, y, z) whose z is the named axis
fn axes(a: &Args, i: usize) -> R<(V, V, V)> {
    match a.str(i)? { "z" => Ok((X, Y, Z)), "x" => Ok((Y, Z, X)), "y" => Ok((Z, X, Y)), o => fail("E_PARAM", format!("`axis` must be \"x\", \"y\" or \"z\", got \"{o}\"")) }
}
fn made(r: Result<Body, brep::make::MakeError>) -> R { r.map(|b| Value::Solid(Arc::new(b))).or_else(|e| fail("E_PARAM", e.to_string())) }
fn moved(r: Result<Body, brep::xform::XformError>) -> R { r.map(|b| Value::Solid(Arc::new(b))).or_else(|e| fail("E_PARAM", format!("{e:?}"))) }
fn op_cylinder(a: &Args) -> R {
    let (r, h) = (positive("r", a.num(0)?)?, positive("h", a.num(1)?)?);
    let (x, y, z) = axes(a, 3)?;
    Ok(Value::Solid(Arc::new(brep::make::cylinder(a.vec3(2)?, r, h / 2.0, x, y, z))))
}
fn op_sphere(a: &Args) -> R { made(brep::make::sphere(a.vec3(1)?, a.num(0)?)) }
/// base circle r1 at `at`, top circle r2 at `at + h` along the axis
/// `at` is the centre of the axis segment (as for `cylinder`); `brep::make::cone` takes the centre of the `r1` end
fn op_cone(a: &Args) -> R { let (x, y, z) = axes(a, 4)?; let h = a.num(2)?; made(brep::make::cone(brep::geom::sub(a.vec3(3)?, brep::geom::mulv(z, h / 2.0)), a.num(0)?, a.num(1)?, h, x, y, z)) }
fn op_torus(a: &Args) -> R { let (x, y, z) = axes(a, 3)?; made(brep::make::torus(a.vec3(2)?, a.num(0)?, a.num(1)?, x, y, z)) }
fn op_select_edges(a: &Args) -> R { crate::select::select(a.solid(0)?, a.str(1)?, a.str(2)?, a.vec3(3)?, a.vec3(4)?).map(|s| Value::Edges(Arc::new(s))) }
fn op_nearest_edge(a: &Args) -> R { crate::select::nearest(a.solid(0)?, a.vec3(1)?).map(|s| Value::Edges(Arc::new(s))) }
fn op_select_faces(a: &Args) -> R { crate::select::select_faces(a.solid(0)?, a.str(1)?, a.str(2)?, a.vec3(3)?).map(|s| Value::Faces(Arc::new(s))) }
fn op_nearest_face(a: &Args) -> R { crate::select::nearest_face(a.solid(0)?, a.vec3(1)?).map(|s| Value::Faces(Arc::new(s))) }
/// the edges bounding the selected faces
fn op_edges_of(a: &Args) -> R { Ok(Value::Edges(Arc::new(crate::select::boundary_edges(a.faces(0)?)))) }
/// size of an edge or face selection
fn op_count(a: &Args) -> R {
    match a.v.first().map(|v| &**v) { Some(Value::Faces(f)) => Ok(Value::Num(f.faces.len() as f64)), _ => Ok(Value::Num(a.edges(0)?.edges.len() as f64)) }
}
fn blended(r: Result<Body, brep::blend::BlendError>) -> R { r.map(|b| Value::Solid(Arc::new(b))).or_else(|e| fail("E_BLEND", e.to_string())) }
fn op_fillet(a: &Args) -> R { let s = a.solid(0)?; blended(brep::blend::fillet(s, crate::select::edges_of(a.edges(1)?, s)?, a.num(2)?)) }
fn op_chamfer(a: &Args) -> R { let s = a.solid(0)?; blended(brep::blend::chamfer(s, crate::select::edges_of(a.edges(1)?, s)?, a.num(2)?)) }
fn op_translate(a: &Args) -> R { moved(brep::xform::translate(a.solid(0)?, a.vec3(1)?)) }
/// right-handed rotation by `angle` (radians; write `30deg` for degrees) about the line through `about` along `axis`
fn op_rotate(a: &Args) -> R { moved(brep::xform::rotate(a.solid(0)?, a.vec3(3)?, a.vec3(1)?, a.num(2)?)) }
/// `base` combined with all tools in one multi-tool boolean (`brep::boolean::boolean_many`)
fn many_boolean(a: &Args, op: Op) -> R {
    let tools = a.tools(1)?;
    let refs: Vec<&Body> = tools.iter().map(|t| t.as_ref()).collect();
    let (b, st) = boolean_many_with(a.solid(0)?, &refs, op, a.workers, a.faces);
    if st.dangling > 0 || st.on > 0 { return fail("E_BOOLEAN", format!("boolean failed: {} dangling cut ends, {} unclassified regions", st.dangling, st.on)); }
    Ok(Value::Solid(Arc::new(b)))
}
fn op_cut(a: &Args) -> R { many_boolean(a, Op::Difference) }
fn op_union(a: &Args) -> R { many_boolean(a, Op::Union) }
fn op_intersect(a: &Args) -> R { many_boolean(a, Op::Intersection) }
/// a STEP file in its own units (mm for the usual files)
fn op_import(a: &Args) -> R {
    let path = a.str(0)?;
    let raw = std::fs::read(path).or_else(|e| fail("E_IO", format!("cannot read `{path}`: {e}")))?;
    let part = a.str(1)?;
    match brep::step::from_bytes_part(&raw, a.workers, brep::step::Units::Model, (!part.is_empty()).then_some(part)) {
        Ok(i) => Ok(Value::Solid(Arc::new(i.body))),
        Err(e) => fail("E_IMPORT", format!("cannot import `{path}`: {e}")),
    }
}

/// Faces of all shells.
pub fn faces_of(b: &Body) -> Vec<Id<Face>> { b.shell_faces().collect() }
/// Exact-surface volume; fails when a face's triangulation lost area (the value would be wrong).
pub fn volume_of(b: &Body) -> R<f64> {
    let (v, bad) = brep::mesh::volume(b, &faces_of(b));
    if bad > 0 { fail("E_KERNEL", format!("volume unreliable: {bad} face triangulations lost area")) } else { Ok(v) }
}
/// Number of distinct edges used by faces.
pub fn edge_count(b: &Body) -> usize { b.edge_uses().iter().filter(|&&u| u > 0).count() }
/// Checker verdict with 5 samples per edge.
pub fn is_valid(b: &Body, workers: usize) -> bool { brep::check::check(b, 5, workers).violations() == 0 }
/// Chordal tolerance for derived geometry: 1e-4 of the vertex bounding-box diagonal.
fn auto_chord(b: &Body) -> f64 {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for (_, v) in b.vertices.iter() { for k in 0..3 { lo[k] = lo[k].min(v.p[k]); hi[k] = hi[k].max(v.p[k]); } }
    let d = (0..3).map(|k| (hi[k] - lo[k]).max(0.0).powi(2)).sum::<f64>().sqrt();
    if d > 0.0 { d * 1e-4 } else { 1e-6 }
}
/// Bounding box from the vertices and 128 samples of every edge curve (exact for polyhedra; for circles the error is
/// at most 3e-4 of the radius; extrema interior to a curved face with no edge extremum are not seen).
pub fn bbox_of(b: &Body) -> R<[V; 2]> {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let mut add = |p: V| for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); };
    let used = b.edge_uses();
    for (_, e) in b.edges.iter().filter(|(id, _)| used[id.ix()] > 0) {
        e.v.iter().for_each(|v| add(b.vertices.get(*v).p));
        if let Some(c) = &e.curve { for k in 0..=128 { add(c.ev(e.t[0] + (e.t[1] - e.t[0]) * k as f64 / 128.0).0); } }
    }
    if lo[0] > hi[0] { fail("E_EMPTY", "solid has no edges") } else { Ok([lo, hi]) }
}
/// Surface area of the tessellation at `auto_chord` (relative error ~1e-3 on curved faces). brep has no exact area
/// function, and tessellation is slow (seconds for a plate with a hole), so metrics do not include it.
pub fn area_of(b: &Body, workers: usize) -> R<f64> {
    let (m, _) = tessellate(b, &faces_of(b), &Opts { chord: auto_chord(b), ..Default::default() }, workers);
    if m.tri.is_empty() { return fail("E_EMPTY", "solid has no faces"); }
    Ok(m.tri.iter().map(|t| { let (a, b, c) = (m.pos[t[0] as usize], m.pos[t[1] as usize], m.pos[t[2] as usize]); brep::geom::norm(brep::geom::cross(brep::geom::sub(b, a), brep::geom::sub(c, a))) / 2.0 }).sum())
}
fn mesh_of(b: &Body, chord: f64, workers: usize) -> MeshInfo {
    let (m, st) = tessellate(b, &faces_of(b), &Opts { chord, ..Default::default() }, workers);
    let (open, nonman) = open_edges(&m);
    MeshInfo { volume: brep::tess::mesh_volume(&m), triangles: m.tri.len(), open_edges: open, nonmanifold: nonman, empty_faces: st.empty }
}
fn vec_value(v: V) -> Value { Value::List(v.iter().map(|x| Value::Num(*x)).collect()) }

fn op_volume(a: &Args) -> R { Ok(Value::Num(volume_of(a.solid(0)?)?)) }
/// Surface area of a solid (tessellated), or exact enclosed area of a sketch.
fn op_area(a: &Args) -> R {
    match a.v.first().map(|v| &**v) { Some(Value::Sketch(s)) => Ok(Value::Num(sketch::area(s))), _ => Ok(Value::Num(area_of(a.solid(0)?, a.workers)?)) }
}
fn op_bbox(a: &Args) -> R { let bb = bbox_of(a.solid(0)?)?; Ok(Value::List(vec![vec_value(bb[0]), vec_value(bb[1])])) }
/// Extent of the bounding box along x, y, z.
fn op_size(a: &Args) -> R { let bb = bbox_of(a.solid(0)?)?; Ok(vec_value([0, 1, 2].map(|k| bb[1][k] - bb[0][k]))) }
/// Centre of the bounding box.
fn op_center(a: &Args) -> R { let bb = bbox_of(a.solid(0)?)?; Ok(vec_value([0, 1, 2].map(|k| (bb[1][k] + bb[0][k]) / 2.0))) }
/// Component `i` (0, 1, 2) of a vec3.
fn op_get(a: &Args) -> R {
    let (v, i) = (a.vec3(0)?, a.num(1)?);
    if i.fract() == 0.0 && (0.0..3.0).contains(&i) { Ok(Value::Num(v[i as usize])) } else { fail("E_PARAM", format!("index must be 0, 1 or 2, got {i}")) }
}
fn op_faces(a: &Args) -> R { Ok(Value::Num(a.solid(0)?.shell_faces().count() as f64)) }
fn op_edges(a: &Args) -> R { Ok(Value::Num(edge_count(a.solid(0)?) as f64)) }
fn op_valid(a: &Args) -> R { Ok(Value::Bool(is_valid(a.solid(0)?, a.workers))) }
fn op_mesh(a: &Args) -> R { Ok(Value::Mesh(Arc::new(mesh_of(a.solid(0)?, positive("chord", a.num(1)?)?, a.workers)))) }
fn op_triangles(a: &Args) -> R { Ok(Value::Num(a.mesh(0)?.triangles as f64)) }
/// Enclosed volume of the triangle mesh (chord-limited; use it where exact `volume` is too slow).
fn op_mesh_volume(a: &Args) -> R { Ok(Value::Num(a.mesh(0)?.volume)) }
fn op_closed(a: &Args) -> R { Ok(Value::Bool(a.mesh(0)?.closed())) }

fn finite(x: f64) -> R { if x.is_finite() { Ok(Value::Num(x)) } else { fail("E_MATH", "result is not a finite number") } }
fn op_sqrt(a: &Args) -> R { let x = a.num(0)?; if x < 0.0 { fail("E_MATH", format!("sqrt of negative number {x}")) } else { finite(x.sqrt()) } }
fn op_abs(a: &Args) -> R { finite(a.num(0)?.abs()) }
fn op_floor(a: &Args) -> R { finite(a.num(0)?.floor()) }
fn op_min(a: &Args) -> R { finite(a.num(0)?.min(a.num(1)?)) }
fn op_max(a: &Args) -> R { finite(a.num(0)?.max(a.num(1)?)) }
/// Own (platform-independent) sine of an angle in radians.
fn op_sin(a: &Args) -> R { finite(kcore::own_sin(a.num(0)?)) }
/// cos x = sin(x + pi/2) with the own sine.
fn op_cos(a: &Args) -> R { finite(kcore::own_sin(a.num(0)? + std::f64::consts::FRAC_PI_2)) }

const fn on_plane() -> Param { p("on", PK::Str, Def::Str("xy")) }
const fn plane_origin() -> Param { point("origin", ORIGIN) }
const BOX: [Param; 4] = [len("x"), len("y"), len("z"), point("at", ORIGIN)];
const CYL: [Param; 4] = [len("r"), len("h"), point("at", ORIGIN), p("axis", PK::Str, Def::Str("z"))];
const SPH: [Param; 2] = [len("r"), point("at", ORIGIN)];
const CONE: [Param; 5] = [len("r1"), len("r2"), len("h"), point("at", ORIGIN), p("axis", PK::Str, Def::Str("z"))];
const TOR: [Param; 4] = [len("big"), len("r"), point("at", ORIGIN), p("axis", PK::Str, Def::Str("z"))];
const MOVE: [Param; 2] = [solid("s"), point("by", Def::Req)];
const ROT: [Param; 4] = [solid("s"), dir3("axis", Def::Req), ang("angle"), point("about", ORIGIN)];
const SEL: [Param; 5] = [solid("s"), p("created_by", PK::Str, Def::Str("any")), p("curve", PK::Str, Def::Str("any")), dir3("normal", ORIGIN), dir3("direction", ORIGIN)];
const SELF: [Param; 4] = [solid("s"), p("created_by", PK::Str, Def::Str("any")), p("surface", PK::Str, Def::Str("any")), dir3("normal", ORIGIN)];
const NEAR: [Param; 2] = [solid("s"), point("to", Def::Req)];
const CNT: [Param; 1] = [p("e", PK::Sel, Def::Req)];
const FACES: [Param; 1] = [p("faces", PK::Faces, Def::Req)];
const FIL: [Param; 3] = [solid("s"), p("edges", PK::Edges, Def::Req), len("r")];
const CHA: [Param; 3] = [solid("s"), p("edges", PK::Edges, Def::Req), len("d")];
const BOOL: [Param; 2] = [solid("a"), tools("tools")];
const S: [Param; 1] = [solid("s")];
const SHAPE: [Param; 1] = [p("s", PK::Shape, Def::Req)];
const MESH: [Param; 2] = [solid("s"), p("chord", PK::Num(Dim::LEN), Def::Num(0.01))];
const M: [Param; 1] = [p("m", PK::Mesh, Def::Req)];
const PATH: [Param; 2] = [p("path", PK::Str, Def::Req), p("part", PK::Str, Def::Str(""))];
const ANY1: [Param; 1] = [any("x")];
const ANG1: [Param; 1] = [ang("x")];
const GET: [Param; 2] = [p("v", PK::Vec(3, Dim::ANY), Def::Req), plain("i")];
const AB: [Param; 2] = [any("a"), any("b")];
const RECT: [Param; 5] = [len("w"), len("h"), point2("at", Def::Vec2([0.0; 2])), on_plane(), plane_origin()];
const CIRC: [Param; 4] = [len("r"), point2("at", Def::Vec2([0.0; 2])), on_plane(), plane_origin()];
const POLY: [Param; 3] = [p("points", PK::Points, Def::Req), on_plane(), plane_origin()];
const SPATH: [Param; 3] = [point2("start", Def::Req), on_plane(), plane_origin()];
const LINE_TO: [Param; 2] = [sketch("s"), point2("to", Def::Req)];
const ARC_TO: [Param; 4] = [sketch("s"), point2("to", Def::Req), point2("center", Def::Req), p("dir", PK::Str, Def::Str("ccw"))];
const SK: [Param; 1] = [sketch("s")];
const SUBT: [Param; 2] = [sketch("s"), p("holes", PK::Sketches, Def::Req)];
const EXTR: [Param; 3] = [sketch("s"), len("h"), dir3("dir", ORIGIN)];
const REVO: [Param; 4] = [sketch("s"), dir3("axis_dir", Def::Req), point("axis_origin", ORIGIN), p("angle", PK::Num(Dim::ANG), Def::Num(std::f64::consts::TAU))];

/// result kinds: fixed, the same as the first argument, both arguments unified, an element of the first, a root
fn fixed(k: Kind) -> Result<Kind, String> { Ok(k) }
fn same(k: &[Kind]) -> Result<Kind, String> { Ok(k[0].clone()) }
fn both(k: &[Kind]) -> Result<Kind, String> { k[0].unify(&k[1]).ok_or_else(|| format!("{} and {} have different dimensions", k[0], k[1])) }
fn element(k: &[Kind]) -> Result<Kind, String> { match &k[0] { Kind::List(e, _) => Ok((**e).clone()), o => Ok(o.clone()) } }
fn root(k: &[Kind]) -> Result<Kind, String> {
    match &k[0] { Kind::Num(d) => d.sqrt().map(Kind::Num).ok_or_else(|| format!("the square root of a {d} has no whole unit")), o => Ok(o.clone()) }
}

/// All ops. Order does not matter; names must be unique.
pub static OPS: &[OpDef] = &[
    OpDef { name: "box", npos: 3, params: &BOX, ret: |_| fixed(Kind::Solid), fold: false, run: op_box },
    OpDef { name: "cylinder", npos: 0, params: &CYL, ret: |_| fixed(Kind::Solid), fold: false, run: op_cylinder },
    OpDef { name: "sphere", npos: 1, params: &SPH, ret: |_| fixed(Kind::Solid), fold: false, run: op_sphere },
    OpDef { name: "cone", npos: 0, params: &CONE, ret: |_| fixed(Kind::Solid), fold: false, run: op_cone },
    OpDef { name: "torus", npos: 0, params: &TOR, ret: |_| fixed(Kind::Solid), fold: false, run: op_torus },
    OpDef { name: "translate", npos: 1, params: &MOVE, ret: |_| fixed(Kind::Solid), fold: false, run: op_translate },
    OpDef { name: "rotate", npos: 1, params: &ROT, ret: |_| fixed(Kind::Solid), fold: false, run: op_rotate },
    OpDef { name: "rect", npos: 2, params: &RECT, ret: |_| fixed(Kind::Sketch), fold: false, run: sketch::op_rect },
    OpDef { name: "circle", npos: 1, params: &CIRC, ret: |_| fixed(Kind::Sketch), fold: false, run: sketch::op_circle },
    OpDef { name: "polygon", npos: 1, params: &POLY, ret: |_| fixed(Kind::Sketch), fold: false, run: sketch::op_polygon },
    OpDef { name: "path", npos: 1, params: &SPATH, ret: |_| fixed(Kind::Sketch), fold: false, run: sketch::op_path },
    OpDef { name: "line_to", npos: 2, params: &LINE_TO, ret: |_| fixed(Kind::Sketch), fold: false, run: sketch::op_line_to },
    OpDef { name: "arc_to", npos: 2, params: &ARC_TO, ret: |_| fixed(Kind::Sketch), fold: false, run: sketch::op_arc_to },
    OpDef { name: "close", npos: 1, params: &SK, ret: |_| fixed(Kind::Sketch), fold: false, run: sketch::op_close },
    OpDef { name: "subtract", npos: 2, params: &SUBT, ret: |_| fixed(Kind::Sketch), fold: false, run: sketch::op_subtract },
    OpDef { name: "extrude", npos: 1, params: &EXTR, ret: |_| fixed(Kind::Solid), fold: false, run: sketch::op_extrude },
    OpDef { name: "revolve", npos: 1, params: &REVO, ret: |_| fixed(Kind::Solid), fold: false, run: sketch::op_revolve },
    OpDef { name: "select_edges", npos: 1, params: &SEL, ret: |_| fixed(Kind::Edges), fold: false, run: op_select_edges },
    OpDef { name: "nearest_edge", npos: 1, params: &NEAR, ret: |_| fixed(Kind::Edges), fold: false, run: op_nearest_edge },
    OpDef { name: "select_faces", npos: 1, params: &SELF, ret: |_| fixed(Kind::Faces), fold: false, run: op_select_faces },
    OpDef { name: "nearest_face", npos: 1, params: &NEAR, ret: |_| fixed(Kind::Faces), fold: false, run: op_nearest_face },
    OpDef { name: "edges_of", npos: 1, params: &FACES, ret: |_| fixed(Kind::Edges), fold: false, run: op_edges_of },
    OpDef { name: "count", npos: 1, params: &CNT, ret: |_| fixed(Kind::NUM), fold: false, run: op_count },
    OpDef { name: "fillet", npos: 1, params: &FIL, ret: |_| fixed(Kind::Solid), fold: false, run: op_fillet },
    OpDef { name: "chamfer", npos: 1, params: &CHA, ret: |_| fixed(Kind::Solid), fold: false, run: op_chamfer },
    OpDef { name: "cut", npos: 2, params: &BOOL, ret: |_| fixed(Kind::Solid), fold: false, run: op_cut },
    OpDef { name: "union", npos: 2, params: &BOOL, ret: |_| fixed(Kind::Solid), fold: false, run: op_union },
    OpDef { name: "intersect", npos: 2, params: &BOOL, ret: |_| fixed(Kind::Solid), fold: false, run: op_intersect },
    OpDef { name: "import", npos: 1, params: &PATH, ret: |_| fixed(Kind::Solid), fold: false, run: op_import },
    OpDef { name: "volume", npos: 1, params: &S, ret: |_| fixed(Kind::Num(Dim::VOL)), fold: false, run: op_volume },
    OpDef { name: "area", npos: 1, params: &SHAPE, ret: |_| fixed(Kind::Num(Dim::AREA)), fold: false, run: op_area },
    OpDef { name: "bbox", npos: 1, params: &S, ret: |_| fixed(Kind::List(Box::new(Kind::vec(3, Dim::LEN)), 2)), fold: false, run: op_bbox },
    OpDef { name: "size", npos: 1, params: &S, ret: |_| fixed(Kind::vec(3, Dim::LEN)), fold: false, run: op_size },
    OpDef { name: "center", npos: 1, params: &S, ret: |_| fixed(Kind::vec(3, Dim::LEN)), fold: false, run: op_center },
    OpDef { name: "get", npos: 2, params: &GET, ret: element, fold: true, run: op_get },
    OpDef { name: "faces", npos: 1, params: &S, ret: |_| fixed(Kind::NUM), fold: false, run: op_faces },
    OpDef { name: "edges", npos: 1, params: &S, ret: |_| fixed(Kind::NUM), fold: false, run: op_edges },
    OpDef { name: "valid", npos: 1, params: &S, ret: |_| fixed(Kind::Bool), fold: false, run: op_valid },
    OpDef { name: "mesh", npos: 1, params: &MESH, ret: |_| fixed(Kind::Mesh), fold: false, run: op_mesh },
    OpDef { name: "triangles", npos: 1, params: &M, ret: |_| fixed(Kind::NUM), fold: false, run: op_triangles },
    OpDef { name: "mesh_volume", npos: 1, params: &M, ret: |_| fixed(Kind::Num(Dim::VOL)), fold: false, run: op_mesh_volume },
    OpDef { name: "closed", npos: 1, params: &M, ret: |_| fixed(Kind::Bool), fold: false, run: op_closed },
    OpDef { name: "sqrt", npos: 1, params: &ANY1, ret: root, fold: true, run: op_sqrt },
    OpDef { name: "abs", npos: 1, params: &ANY1, ret: same, fold: true, run: op_abs },
    OpDef { name: "floor", npos: 1, params: &ANY1, ret: same, fold: true, run: op_floor },
    OpDef { name: "sin", npos: 1, params: &ANG1, ret: |_| fixed(Kind::NUM), fold: true, run: op_sin },
    OpDef { name: "cos", npos: 1, params: &ANG1, ret: |_| fixed(Kind::NUM), fold: true, run: op_cos },
    OpDef { name: "min", npos: 2, params: &AB, ret: both, fold: true, run: op_min },
    OpDef { name: "max", npos: 2, params: &AB, ret: both, fold: true, run: op_max },
];
pub fn find_op(name: &str) -> Option<usize> { OPS.iter().position(|o| o.name == name) }

/// Why an operator does not apply: error code, message, hint.
pub type KindErr = (&'static str, String, String);
/// Result kind of `a op b` (dimensions included), or why the operator does not apply.
pub fn bin_kind(op: BinOp, a: &Kind, b: &Kind) -> Result<Kind, KindErr> {
    use BinOp::*;
    let cmp = matches!(op, Lt | Le | Gt | Ge | Eq | Ne);
    let vec = |k: &Kind| match k { Kind::List(e, n) => match **e { Kind::Num(d) => Some((*n, d)), _ => None }, _ => None };
    let unit_err = || {
        let verb = match op { Add => "add", Sub => "subtract", _ => "compare" };
        ("E_UNIT", format!("cannot {verb} {a} and {b}"), format!("only quantities of one dimension can be added, subtracted or compared (a plain number adopts the other side's unit); {}", crate::units::UNIT_HINT))
    };
    let same_dim = |x: Dim, y: Dim| x.unify(y).ok_or_else(unit_err);
    let k = match (op, a, b) {
        (Add | Sub, Kind::Num(x), Kind::Num(y)) => Some(Kind::Num(same_dim(*x, *y)?)),
        (Mul, Kind::Num(x), Kind::Num(y)) => Some(Kind::Num(x.mul(*y))),
        (Div, Kind::Num(x), Kind::Num(y)) => Some(Kind::Num(x.div(*y))),
        (_, Kind::Num(x), Kind::Num(y)) if cmp => { same_dim(*x, *y)?; Some(Kind::Bool) }
        (Eq | Ne, Kind::Bool, Kind::Bool) | (Eq | Ne, Kind::Str, Kind::Str) => Some(Kind::Bool),
        (Add | Sub, x, y) => match (vec(x), vec(y)) { (Some((n, dx)), Some((m, dy))) if n == m => Some(Kind::vec(n, same_dim(dx, dy)?)), _ => None },
        (Mul, Kind::Num(s), y) => vec(y).map(|(n, d)| Kind::vec(n, s.mul(d))),
        (Mul | Div, x, Kind::Num(s)) => vec(x).map(|(n, d)| Kind::vec(n, if op == Mul { d.mul(*s) } else { d.div(*s) })),
        _ => None,
    };
    k.ok_or_else(|| ("E_TYPE", format!("operator `{}` is not defined for {a} and {b}", op.symbol()), format!("expected {} operands of the same kind (number or vec3)", op.symbol())))
}
/// `a op b` on values (the rule `bin_kind` types); the result must be finite.
pub fn binary(op: BinOp, a: &Value, b: &Value) -> R {
    use BinOp::*;
    Ok(match (op, a, b) {
        (Add, Value::Num(x), Value::Num(y)) => return finite(x + y),
        (Sub, Value::Num(x), Value::Num(y)) => return finite(x - y),
        (Mul, Value::Num(x), Value::Num(y)) => return finite(x * y),
        (Div, Value::Num(x), Value::Num(y)) => return if *y == 0.0 { fail("E_MATH", "division by zero") } else { finite(x / y) },
        (Lt, Value::Num(x), Value::Num(y)) => Value::Bool(x < y),
        (Le, Value::Num(x), Value::Num(y)) => Value::Bool(x <= y),
        (Gt, Value::Num(x), Value::Num(y)) => Value::Bool(x > y),
        (Ge, Value::Num(x), Value::Num(y)) => Value::Bool(x >= y),
        (Eq, Value::Num(x), Value::Num(y)) => Value::Bool(x == y),
        (Ne, Value::Num(x), Value::Num(y)) => Value::Bool(x != y),
        (Eq, Value::Bool(x), Value::Bool(y)) => Value::Bool(x == y),
        (Ne, Value::Bool(x), Value::Bool(y)) => Value::Bool(x != y),
        (Eq, Value::Str(x), Value::Str(y)) => Value::Bool(x == y),
        (Ne, Value::Str(x), Value::Str(y)) => Value::Bool(x != y),
        (Add | Sub, Value::List(x), Value::List(y)) if x.len() == y.len() => Value::List(x.iter().zip(y).map(|(p, q)| binary(op, p, q)).collect::<R<Vec<_>>>()?),
        (Mul, s @ Value::Num(_), Value::List(y)) => Value::List(y.iter().map(|q| binary(op, s, q)).collect::<R<Vec<_>>>()?),
        (Mul | Div, Value::List(x), s @ Value::Num(_)) => Value::List(x.iter().map(|p| binary(op, p, s)).collect::<R<Vec<_>>>()?),
        _ => return fail("E_TYPE", format!("operator `{}` is not defined for these values", op.symbol())),
    })
}
pub fn negate(a: &Value) -> R {
    match a { Value::Num(x) => Ok(Value::Num(-x)), Value::List(v) => Ok(Value::List(v.iter().map(negate).collect::<R<Vec<_>>>()?)), _ => fail("E_TYPE", "cannot negate this value") }
}
/// logical `not`
pub fn not(a: &Value) -> R { match a { Value::Bool(b) => Ok(Value::Bool(!b)), _ => fail("E_TYPE", "`not` needs a bool") } }
/// `|a - want| <= tol`
pub fn approx(a: &Value, want: &Value, tol: &Value) -> R {
    match (a, want, tol) {
        (Value::Num(a), Value::Num(w), Value::Num(t)) => Ok(Value::Bool((a - w).abs() <= *t)),
        (Value::List(a), Value::List(w), Value::Num(_)) if a.len() == w.len() => {
            a.iter().zip(w).try_fold(Value::Bool(true), |acc, (x, y)| match (acc, approx(x, y, tol)?) { (Value::Bool(p), Value::Bool(q)) => Ok(Value::Bool(p && q)), _ => fail("E_TYPE", "`~` compares numbers") })
        }
        _ => fail("E_TYPE", "`~` compares numbers or vectors of numbers"),
    }
}

/// Run `f`, turning a panic inside the kernel into an error value (a document must never abort the process).
pub fn guard<T>(f: impl FnOnce() -> R<T>) -> R<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(e) => {
            let m = e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_default();
            fail("E_KERNEL", format!("kernel panic: {m}"))
        }
    }
}

/// Content digest of a value for determinism checks: scalars by bits, solids by their counts (the report adds the metrics nodes).
pub fn digest(v: &Value) -> u64 {
    use kcore::{hash_bytes, mix};
    match v {
        Value::Num(x) => mix(1, x.to_bits()),
        Value::Bool(b) => mix(2, *b as u64),
        Value::Str(s) => mix(3, hash_bytes(s.as_bytes())),
        Value::List(l) => l.iter().fold(mix(4, l.len() as u64), |h, x| mix(h, digest(x))),
        Value::Mesh(m) => [m.triangles, m.open_edges, m.nonmanifold, m.empty_faces].iter().fold(mix(5, m.volume.to_bits()), |h, x| mix(h, *x as u64)),
        Value::Edges(e) => e.edges.iter().fold(mix(8, e.edges.len() as u64), |h, x| mix(h, x.0 as u64)),
        Value::Faces(f) => f.faces.iter().fold(mix(9, f.faces.len() as u64), |h, x| mix(h, x.0 as u64)),
        Value::Sketch(s) => mix(10, sketch::digest(s)),
        Value::Err(e) => mix(6, hash_bytes(e.message.as_bytes())),
        Value::Solid(b) => [b.shell_faces().count(), edge_count(b), b.vertices.len()].iter().fold(7, |h, x| mix(h, *x as u64)),
    }
}
