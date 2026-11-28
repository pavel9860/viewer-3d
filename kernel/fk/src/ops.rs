//! The op table: every callable name, its signature and its pure implementation.
//!
//! Adding an op is one `OpDef` entry in `OPS` (name, positional count, parameters, result kind, function). The
//! lowering checks calls against the signature, so `run` only sees well-kinded arguments in parameter order.
use crate::lang::ast::BinOp;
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

/// Parameter kinds accepted by an op.
#[derive(Clone, Copy, Debug)]
pub enum PK { Num, Str, Vec3, Solid, Mesh, Edges, /** a solid or a list of solids */ Tools }
impl PK {
    pub fn name(self) -> &'static str { match self { PK::Num => "number", PK::Str => "string", PK::Vec3 => "vec3", PK::Solid => "solid", PK::Mesh => "mesh", PK::Edges => "edges", PK::Tools => "solid or list of solids" } }
    pub fn accepts(self, k: &Kind) -> bool {
        match (self, k) {
            (PK::Num, Kind::Num) | (PK::Str, Kind::Str) | (PK::Solid, Kind::Solid) | (PK::Mesh, Kind::Mesh) | (PK::Edges, Kind::Edges) | (PK::Tools, Kind::Solid) => true,
            (PK::Vec3, Kind::List(e, 3)) => **e == Kind::Num,
            (PK::Tools, Kind::List(e, _)) => matches!(**e, Kind::Solid | Kind::Any),
            _ => false,
        }
    }
}
pub enum Def { Req, Num(f64), Str(&'static str), Vec(V) }
pub struct Param { pub name: &'static str, pub kind: PK, pub def: Def }
pub struct OpDef {
    pub name: &'static str,
    /// how many leading parameters may be passed positionally (the rest only as `name: value`)
    pub npos: usize,
    pub params: &'static [Param],
    pub ret: fn() -> Kind,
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
        }).collect();
        format!("{}({})", self.name, ps.join(", "))
    }
}
impl Def {
    pub fn value(&self) -> Option<Value> {
        match self { Def::Req => None, Def::Num(x) => Some(Value::Num(*x)), Def::Str(s) => Some(Value::Str((*s).into())), Def::Vec(v) => Some(Value::List(v.iter().map(|x| Value::Num(*x)).collect())) }
    }
}

/// Arguments of one op call in parameter order (defaults filled in), plus the worker budget for this op.
pub struct Args<'a> { pub v: &'a [Arc<Value>], pub workers: usize, pub faces: &'a brep::face_cache::FaceCache }
impl Args<'_> {
    fn bad<T>(&self, i: usize, want: &str) -> R<T> { fail("E_TYPE", format!("argument {i}: expected {want}")) }
    fn num(&self, i: usize) -> R<f64> { match self.v.get(i).map(|a| &**a) { Some(Value::Num(x)) => Ok(*x), _ => self.bad(i, "number") } }
    fn vec3(&self, i: usize) -> R<V> { match self.v.get(i).and_then(|a| a.vec3()) { Some(v) => Ok(v), None => self.bad(i, "vec3") } }
    fn str(&self, i: usize) -> R<&str> { match self.v.get(i).map(|a| &**a) { Some(Value::Str(s)) => Ok(s), _ => self.bad(i, "string") } }
    fn solid(&self, i: usize) -> R<&Arc<Body>> { match self.v.get(i).map(|a| &**a) { Some(Value::Solid(b)) => Ok(b), _ => self.bad(i, "solid") } }
    fn edges(&self, i: usize) -> R<&Arc<crate::select::EdgeSel>> { match self.v.get(i).map(|a| &**a) { Some(Value::Edges(e)) => Ok(e), _ => self.bad(i, "edges") } }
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
const fn num(name: &'static str) -> Param { p(name, PK::Num, Def::Req) }
const fn solid(name: &'static str) -> Param { p(name, PK::Solid, Def::Req) }
const fn tools(name: &'static str) -> Param { p(name, PK::Tools, Def::Req) }

fn positive(name: &str, x: f64) -> R<f64> { if x > 0.0 && x.is_finite() { Ok(x) } else { fail("E_PARAM", format!("`{name}` must be positive, got {x}")) } }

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
fn op_cone(a: &Args) -> R { let (x, y, z) = axes(a, 4)?; made(brep::make::cone(a.vec3(3)?, a.num(0)?, a.num(1)?, a.num(2)?, x, y, z)) }
fn op_torus(a: &Args) -> R { let (x, y, z) = axes(a, 3)?; made(brep::make::torus(a.vec3(2)?, a.num(0)?, a.num(1)?, x, y, z)) }
fn op_select_edges(a: &Args) -> R { crate::select::select(a.solid(0)?, a.str(1)?, a.str(2)?, a.vec3(3)?).map(|s| Value::Edges(Arc::new(s))) }
fn op_nearest_edge(a: &Args) -> R { crate::select::nearest(a.solid(0)?, a.vec3(1)?).map(|s| Value::Edges(Arc::new(s))) }
fn op_count(a: &Args) -> R { Ok(Value::Num(a.edges(0)?.edges.len() as f64)) }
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
    match brep::step::from_bytes_in(&raw, a.workers, brep::step::Units::Model) {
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
fn op_area(a: &Args) -> R { Ok(Value::Num(area_of(a.solid(0)?, a.workers)?)) }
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

const BOX: [Param; 4] = [num("x"), num("y"), num("z"), p("at", PK::Vec3, ORIGIN)];
const CYL: [Param; 4] = [num("r"), num("h"), p("at", PK::Vec3, ORIGIN), p("axis", PK::Str, Def::Str("z"))];
const SPH: [Param; 2] = [num("r"), p("at", PK::Vec3, ORIGIN)];
const CONE: [Param; 5] = [num("r1"), num("r2"), num("h"), p("at", PK::Vec3, ORIGIN), p("axis", PK::Str, Def::Str("z"))];
const TOR: [Param; 4] = [num("big"), num("r"), p("at", PK::Vec3, ORIGIN), p("axis", PK::Str, Def::Str("z"))];
const MOVE: [Param; 2] = [solid("s"), p("by", PK::Vec3, Def::Req)];
const ROT: [Param; 4] = [solid("s"), p("axis", PK::Vec3, Def::Req), num("angle"), p("about", PK::Vec3, ORIGIN)];
const SEL: [Param; 4] = [solid("s"), p("created_by", PK::Str, Def::Str("any")), p("curve", PK::Str, Def::Str("any")), p("normal", PK::Vec3, ORIGIN)];
const NEAR: [Param; 2] = [solid("s"), p("to", PK::Vec3, Def::Req)];
const CNT: [Param; 1] = [p("e", PK::Edges, Def::Req)];
const FIL: [Param; 3] = [solid("s"), p("edges", PK::Edges, Def::Req), num("r")];
const CHA: [Param; 3] = [solid("s"), p("edges", PK::Edges, Def::Req), num("d")];
const BOOL: [Param; 2] = [solid("a"), tools("tools")];
const S: [Param; 1] = [solid("s")];
const MESH: [Param; 2] = [solid("s"), p("chord", PK::Num, Def::Num(0.01))];
const M: [Param; 1] = [p("m", PK::Mesh, Def::Req)];
const PATH: [Param; 1] = [p("path", PK::Str, Def::Req)];
const X1: [Param; 1] = [num("x")];
const GET: [Param; 2] = [p("v", PK::Vec3, Def::Req), num("i")];
const AB: [Param; 2] = [num("a"), num("b")];

/// All ops. Order does not matter; names must be unique.
pub static OPS: &[OpDef] = &[
    OpDef { name: "box", npos: 3, params: &BOX, ret: || Kind::Solid, fold: false, run: op_box },
    OpDef { name: "cylinder", npos: 0, params: &CYL, ret: || Kind::Solid, fold: false, run: op_cylinder },
    OpDef { name: "sphere", npos: 1, params: &SPH, ret: || Kind::Solid, fold: false, run: op_sphere },
    OpDef { name: "cone", npos: 0, params: &CONE, ret: || Kind::Solid, fold: false, run: op_cone },
    OpDef { name: "torus", npos: 0, params: &TOR, ret: || Kind::Solid, fold: false, run: op_torus },
    OpDef { name: "translate", npos: 1, params: &MOVE, ret: || Kind::Solid, fold: false, run: op_translate },
    OpDef { name: "rotate", npos: 1, params: &ROT, ret: || Kind::Solid, fold: false, run: op_rotate },
    OpDef { name: "select_edges", npos: 1, params: &SEL, ret: || Kind::Edges, fold: false, run: op_select_edges },
    OpDef { name: "nearest_edge", npos: 1, params: &NEAR, ret: || Kind::Edges, fold: false, run: op_nearest_edge },
    OpDef { name: "count", npos: 1, params: &CNT, ret: || Kind::Num, fold: false, run: op_count },
    OpDef { name: "fillet", npos: 1, params: &FIL, ret: || Kind::Solid, fold: false, run: op_fillet },
    OpDef { name: "chamfer", npos: 1, params: &CHA, ret: || Kind::Solid, fold: false, run: op_chamfer },
    OpDef { name: "cut", npos: 2, params: &BOOL, ret: || Kind::Solid, fold: false, run: op_cut },
    OpDef { name: "union", npos: 2, params: &BOOL, ret: || Kind::Solid, fold: false, run: op_union },
    OpDef { name: "intersect", npos: 2, params: &BOOL, ret: || Kind::Solid, fold: false, run: op_intersect },
    OpDef { name: "import", npos: 1, params: &PATH, ret: || Kind::Solid, fold: false, run: op_import },
    OpDef { name: "volume", npos: 1, params: &S, ret: || Kind::Num, fold: false, run: op_volume },
    OpDef { name: "area", npos: 1, params: &S, ret: || Kind::Num, fold: false, run: op_area },
    OpDef { name: "bbox", npos: 1, params: &S, ret: || Kind::List(Box::new(Kind::List(Box::new(Kind::Num), 3)), 2), fold: false, run: op_bbox },
    OpDef { name: "size", npos: 1, params: &S, ret: || Kind::List(Box::new(Kind::Num), 3), fold: false, run: op_size },
    OpDef { name: "center", npos: 1, params: &S, ret: || Kind::List(Box::new(Kind::Num), 3), fold: false, run: op_center },
    OpDef { name: "get", npos: 2, params: &GET, ret: || Kind::Num, fold: true, run: op_get },
    OpDef { name: "faces", npos: 1, params: &S, ret: || Kind::Num, fold: false, run: op_faces },
    OpDef { name: "edges", npos: 1, params: &S, ret: || Kind::Num, fold: false, run: op_edges },
    OpDef { name: "valid", npos: 1, params: &S, ret: || Kind::Bool, fold: false, run: op_valid },
    OpDef { name: "mesh", npos: 1, params: &MESH, ret: || Kind::Mesh, fold: false, run: op_mesh },
    OpDef { name: "triangles", npos: 1, params: &M, ret: || Kind::Num, fold: false, run: op_triangles },
    OpDef { name: "mesh_volume", npos: 1, params: &M, ret: || Kind::Num, fold: false, run: op_mesh_volume },
    OpDef { name: "closed", npos: 1, params: &M, ret: || Kind::Bool, fold: false, run: op_closed },
    OpDef { name: "sqrt", npos: 1, params: &X1, ret: || Kind::Num, fold: true, run: op_sqrt },
    OpDef { name: "abs", npos: 1, params: &X1, ret: || Kind::Num, fold: true, run: op_abs },
    OpDef { name: "floor", npos: 1, params: &X1, ret: || Kind::Num, fold: true, run: op_floor },
    OpDef { name: "sin", npos: 1, params: &X1, ret: || Kind::Num, fold: true, run: op_sin },
    OpDef { name: "cos", npos: 1, params: &X1, ret: || Kind::Num, fold: true, run: op_cos },
    OpDef { name: "min", npos: 2, params: &AB, ret: || Kind::Num, fold: true, run: op_min },
    OpDef { name: "max", npos: 2, params: &AB, ret: || Kind::Num, fold: true, run: op_max },
];
pub fn find_op(name: &str) -> Option<usize> { OPS.iter().position(|o| o.name == name) }

/// Result kind of `a op b`, or why the operator does not apply.
pub fn bin_kind(op: BinOp, a: &Kind, b: &Kind) -> Result<Kind, String> {
    use BinOp::*;
    let cmp = matches!(op, Lt | Le | Gt | Ge | Eq | Ne);
    let vec = |k: &Kind| match k { Kind::List(e, n) if **e == Kind::Num => Some(*n), _ => None };
    let k = match (op, a, b) {
        (Add | Sub | Mul | Div, Kind::Num, Kind::Num) => Some(Kind::Num),
        (_, Kind::Num, Kind::Num) if cmp => Some(Kind::Bool),
        (Eq | Ne, Kind::Bool, Kind::Bool) | (Eq | Ne, Kind::Str, Kind::Str) => Some(Kind::Bool),
        (Add | Sub, x, y) if vec(x).is_some() && vec(x) == vec(y) => Some(x.clone()),
        (Mul, Kind::Num, y) if vec(y).is_some() => Some(y.clone()),
        (Mul | Div, x, Kind::Num) if vec(x).is_some() => Some(x.clone()),
        _ => None,
    };
    k.ok_or_else(|| format!("operator `{}` is not defined for {a} and {b}", op.symbol()))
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
/// `|a - want| <= tol`
pub fn approx(a: &Value, want: &Value, tol: &Value) -> R {
    match (a, want, tol) {
        (Value::Num(a), Value::Num(w), Value::Num(t)) => Ok(Value::Bool((a - w).abs() <= *t)),
        _ => fail("E_TYPE", "`~` compares numbers"),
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
        Value::Err(e) => mix(6, hash_bytes(e.message.as_bytes())),
        Value::Solid(b) => [b.shell_faces().count(), edge_count(b), b.vertices.len()].iter().fold(7, |h, x| mix(h, *x as u64)),
    }
}
