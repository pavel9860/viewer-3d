//! Values, their static kinds, and the 128-bit key hasher.
//!
//! All values are immutable. A number is an f64 (lengths in mm, angles in radians; units are resolved by the lexer).
//! A vector is a list of numbers. Errors are values: a failed computation yields `Value::Err`, and every dependant
//! yields a poisoned `Err` without running.
use crate::units::Dim;
use brep::topo::Body;
use kcore::{hash_bytes, mix};
use std::fmt;
use std::sync::Arc;

/// Static kind of a graph node or constant, known before evaluation. A number carries its dimension (`units.rs`).
#[derive(Clone, Debug, PartialEq)]
pub enum Kind { Num(Dim), Bool, Str, Solid, Mesh, /** edges of one solid */ Edges, /** faces of one solid */ Faces, /** planar profile */ Sketch, /// elements, length; `Any` elements only for the empty list
    List(Box<Kind>, usize), Any }
impl Kind {
    pub const NUM: Kind = Kind::Num(Dim::NONE);
    pub const LEN: Kind = Kind::Num(Dim::LEN);
    /// list of `n` numbers of dimension `d`
    pub fn vec(n: usize, d: Dim) -> Kind { Kind::List(Box::new(Kind::Num(d)), n) }
    /// The one kind both sides can be read as (plain numbers adopt the other dimension), if there is one.
    pub fn unify(&self, o: &Kind) -> Option<Kind> {
        match (self, o) {
            (Kind::Num(a), Kind::Num(b)) => a.unify(*b).map(Kind::Num),
            (Kind::Any, k) | (k, Kind::Any) => Some(k.clone()),
            (Kind::List(a, n), Kind::List(b, m)) if n == m => a.unify(b).map(|e| Kind::List(Box::new(e), *n)),
            (a, b) if a == b => Some(a.clone()),
            _ => None,
        }
    }
}
impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Kind::Num(d) => write!(f, "{d}"), Kind::Bool => write!(f, "bool"), Kind::Str => write!(f, "string"),
            Kind::Solid => write!(f, "solid"), Kind::Mesh => write!(f, "mesh"), Kind::Edges => write!(f, "edges"), Kind::Faces => write!(f, "faces"),
            Kind::Sketch => write!(f, "sketch"), Kind::Any => write!(f, "any"),
            Kind::List(e, n @ (2 | 3)) if matches!(**e, Kind::Num(_)) => match **e { Kind::Num(Dim::NONE) => write!(f, "vec{n}"), Kind::Num(d) => write!(f, "vec{n} of {d}"), _ => Ok(()) },
            Kind::List(e, n) => write!(f, "list<{e}>[{n}]"),
        }
    }
}

/// Triangle mesh summary (the triangles themselves are not kept).
#[derive(Debug, PartialEq)]
pub struct MeshInfo { pub volume: f64, pub triangles: usize, pub open_edges: usize, pub nonmanifold: usize, pub empty_faces: usize }
impl MeshInfo { pub fn closed(&self) -> bool { self.triangles > 0 && self.open_edges == 0 && self.nonmanifold == 0 && self.empty_faces == 0 } }

/// Why a node failed. `poisoned`: it did not fail itself, an input did.
#[derive(Debug, PartialEq)]
pub struct Failure { pub code: &'static str, pub message: String, pub poisoned: bool }

#[derive(Clone)]
pub enum Value { Num(f64), Bool(bool), Str(Arc<str>), List(Vec<Value>), Solid(Arc<Body>), Mesh(Arc<MeshInfo>), Edges(Arc<crate::select::EdgeSel>), Faces(Arc<crate::select::FaceSel>), Sketch(Arc<crate::sketch::Sketch>), Err(Arc<Failure>) }

impl fmt::Debug for Value { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { match self { Value::Num(x) => write!(f, "{x}"), Value::Err(e) => write!(f, "error {}", e.code), v => write!(f, "<{}>", v.kind()) } } }

impl Value {
    pub fn kind(&self) -> Kind {
        match self {
            Value::Num(_) => Kind::NUM, Value::Bool(_) => Kind::Bool, Value::Str(_) => Kind::Str, Value::Solid(_) => Kind::Solid, Value::Mesh(_) => Kind::Mesh, Value::Edges(_) => Kind::Edges, Value::Faces(_) => Kind::Faces, Value::Sketch(_) => Kind::Sketch,
            Value::List(v) => Kind::List(Box::new(v.first().map_or(Kind::Any, Value::kind)), v.len()),
            Value::Err(_) => Kind::Any,
        }
    }
    pub fn vec3(&self) -> Option<[f64; 3]> {
        match self { Value::List(v) if v.len() == 3 => match (&v[0], &v[1], &v[2]) { (Value::Num(a), Value::Num(b), Value::Num(c)) => Some([*a, *b, *c]), _ => None }, _ => None }
    }
    pub fn vec2(&self) -> Option<[f64; 2]> {
        match self { Value::List(v) if v.len() == 2 => match (&v[0], &v[1]) { (Value::Num(a), Value::Num(b)) => Some([*a, *b]), _ => None }, _ => None }
    }
    /// Feed the canonical bits of a constant into `h` (-0 equals 0; solids and errors never occur in constants).
    pub fn feed(&self, h: &mut Hasher) {
        match self {
            Value::Num(x) => { h.word(1); h.word(if *x == 0.0 { 0 } else { x.to_bits() }); }
            Value::Bool(b) => { h.word(2); h.word(*b as u64); }
            Value::Str(s) => { h.word(3); h.bytes(s.as_bytes()); }
            Value::List(v) => { h.word(4); h.word(v.len() as u64); v.iter().for_each(|x| x.feed(h)); }
            Value::Solid(_) | Value::Mesh(_) | Value::Edges(_) | Value::Faces(_) | Value::Sketch(_) | Value::Err(_) => h.word(5),
        }
    }
}

/// 128-bit streaming hash: two lanes of `kcore::mix` with different seeds, the second also folding in the first.
/// Not cryptographic; collisions are assumed not to occur.
pub struct Hasher { a: u64, b: u64 }
impl Hasher {
    pub fn new() -> Hasher { Hasher { a: 0x243F_6A88_85A3_08D3, b: 0x1319_8A2E_0370_7344 } }
    pub fn word(&mut self, w: u64) { self.a = mix(self.a, w); self.b = mix(self.b.rotate_left(23) ^ 0xA409_3822_299F_31D0, w ^ self.a); }
    pub fn bytes(&mut self, s: &[u8]) { self.word(s.len() as u64); self.word(hash_bytes(s)); }
    pub fn key(&self) -> u128 { (self.a as u128) << 64 | self.b as u128 }
}
impl Default for Hasher { fn default() -> Self { Hasher::new() } }
