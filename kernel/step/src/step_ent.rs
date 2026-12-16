//! STEP instances as values. Geometry is interned (equal values are one instance, whatever the body shares),
//! topology is appended; the text is rendered at the end, in chunks on several threads, the same bytes for any
//! number of workers.
use kcore::fxhash::{Fx, FxMap};
use std::fmt::Write;
use std::hash::{BuildHasher, BuildHasherDefault};

/// a real by its bits (hashable, equal exactly when the numbers are); -0 and 0 are one value
pub type R = u64;
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Ent {
    Point([R; 3]),
    Dir([R; 3]),
    Vector(u32, R),
    Axis2 { p: u32, z: u32, x: u32 },
    Axis1 { p: u32, d: u32 },
    Line { p: u32, v: u32 },
    Circle { ax: u32, r: R },
    Ellipse { ax: u32, a: R, b: R },
    /// `w` is empty for a non-rational spline
    BCurve { deg: u32, pts: Vec<u32>, mults: Vec<u32>, knots: Vec<R>, w: Vec<R> },
    /// control point rows (`nv` per row), weights row by row (empty: non-rational)
    BSurf { pu: u32, pv: u32, nv: u32, pts: Vec<u32>, um: Vec<u32>, vm: Vec<u32>, uk: Vec<R>, vk: Vec<R>, w: Vec<R> },
    Plane(u32),
    Cylinder(u32, R),
    Cone(u32, R),
    Sphere(u32, R),
    Torus(u32, R, R),
    Extrusion(u32, u32),
    Revolution(u32, u32),
    Vertex(u32),
    EdgeCurve { v: [u32; 2], c: u32, same: bool },
    OrientedEdge(u32, bool),
    Loop(Vec<u32>),
    Bound { lp: u32, outer: bool },
    Face { bounds: Vec<u32>, s: u32, same: bool },
    /// text without numbers of its own
    Raw(String),
}

#[derive(Default)]
pub struct Table { ents: Vec<Ent>, index: FxMap<u64, u32>, pub bad: bool }

impl Table {
    pub fn len(&self) -> usize { self.ents.len() }
    pub fn is_empty(&self) -> bool { self.ents.is_empty() }
    /// a real as stored; a number that is not finite marks the table bad (and is written as 0)
    pub fn r(&mut self, x: f64) -> R {
        if !x.is_finite() { self.bad = true; return 0; }
        (if x == 0.0 { 0.0 } else { x }).to_bits()
    }
    pub fn rs(&mut self, v: [f64; 3]) -> [R; 3] { [self.r(v[0]), self.r(v[1]), self.r(v[2])] }
    /// a new instance; its number
    pub fn add(&mut self, e: Ent) -> u32 { self.ents.push(e); self.ents.len() as u32 }
    /// the instance of this value (the earlier one, when there is one)
    pub fn geo(&mut self, e: Ent) -> u32 {
        let mut key = BuildHasherDefault::<Fx>::default().hash_one(&e);
        loop {
            match self.index.get(&key) {
                None => { let i = self.add(e); self.index.insert(key, i); return i; }
                Some(&i) if self.ents[i as usize - 1] == e => return i,
                Some(_) => key = key.wrapping_add(1),
            }
        }
    }

    /// instances `#1=...;` onward, rendered by `workers` threads in chunks
    pub fn render(&self, workers: usize) -> String {
        const CHUNK: usize = 2048;
        let parts = brep::par::map(self.ents.len().div_ceil(CHUNK), workers, |c| {
            let mut s = String::with_capacity(CHUNK * 64);
            for (i, e) in self.ents.iter().enumerate().take(((c + 1) * CHUNK).min(self.ents.len())).skip(c * CHUNK) {
                let _ = write!(s, "#{}=", i + 1);
                text(e, &mut s);
                s.push_str(";\n");
            }
            s
        });
        let mut out = String::with_capacity(parts.iter().map(|p| p.len()).sum());
        for p in parts { out.push_str(&p); }
        out
    }
}

/// shortest text of a real that reads back to the same bits, in STEP's real syntax
pub fn real(o: &mut String, bits: R) {
    let x = f64::from_bits(bits);
    let at = o.len();
    let _ = write!(o, "{x:?}");
    if let Some(i) = o[at..].find('e') {
        let rest = o[at + i + 1..].to_string();
        let dot = o[at..at + i].contains('.');
        o.truncate(at + i);
        if !dot { o.push('.'); }
        o.push('E');
        o.push_str(&rest);
    } else if o.ends_with(".0") { o.pop(); }
}
fn reals(o: &mut String, v: &[R]) {
    o.push('(');
    for (i, &x) in v.iter().enumerate() { if i > 0 { o.push(','); } real(o, x); }
    o.push(')');
}
fn refs(o: &mut String, v: &[u32]) {
    o.push('(');
    for (i, x) in v.iter().enumerate() { if i > 0 { o.push(','); } let _ = write!(o, "#{x}"); }
    o.push(')');
}
fn ints(o: &mut String, v: &[u32]) {
    o.push('(');
    for (i, x) in v.iter().enumerate() { if i > 0 { o.push(','); } let _ = write!(o, "{x}"); }
    o.push(')');
}
fn flag(b: bool) -> &'static str { if b { ".T." } else { ".F." } }

fn text(e: &Ent, o: &mut String) {
    match e {
        Ent::Point(p) => { o.push_str("CARTESIAN_POINT('',"); reals(o, p); o.push(')'); }
        Ent::Dir(d) => { o.push_str("DIRECTION('',"); reals(o, d); o.push(')'); }
        Ent::Vector(d, m) => { let _ = write!(o, "VECTOR('',#{d},"); real(o, *m); o.push(')'); }
        Ent::Axis2 { p, z, x } => { let _ = write!(o, "AXIS2_PLACEMENT_3D('',#{p},#{z},#{x})"); }
        Ent::Axis1 { p, d } => { let _ = write!(o, "AXIS1_PLACEMENT('',#{p},#{d})"); }
        Ent::Line { p, v } => { let _ = write!(o, "LINE('',#{p},#{v})"); }
        Ent::Circle { ax, r } => { let _ = write!(o, "CIRCLE('',#{ax},"); real(o, *r); o.push(')'); }
        Ent::Ellipse { ax, a, b } => { let _ = write!(o, "ELLIPSE('',#{ax},"); real(o, *a); o.push(','); real(o, *b); o.push(')'); }
        Ent::BCurve { deg, pts, mults, knots, w } => {
            let rational = !w.is_empty();
            if rational { o.push_str("(BOUNDED_CURVE() B_SPLINE_CURVE("); } else { o.push_str("B_SPLINE_CURVE_WITH_KNOTS('',"); }
            let _ = write!(o, "{deg},");
            refs(o, pts);
            o.push_str(",.UNSPECIFIED.,.F.,.F.");
            if rational { o.push_str(") B_SPLINE_CURVE_WITH_KNOTS("); } else { o.push(','); }
            ints(o, mults); o.push(','); reals(o, knots); o.push_str(",.UNSPECIFIED.");
            if rational { o.push_str(") CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE("); reals(o, w); o.push_str(") REPRESENTATION_ITEM(''))"); } else { o.push(')'); }
        }
        Ent::BSurf { pu, pv, nv, pts, um, vm, uk, vk, w } => {
            let rational = !w.is_empty();
            let nv = *nv as usize;
            if rational { o.push_str("(BOUNDED_SURFACE() B_SPLINE_SURFACE("); } else { o.push_str("B_SPLINE_SURFACE_WITH_KNOTS('',"); }
            let _ = write!(o, "{pu},{pv},(");
            for (i, r) in pts.chunks(nv).enumerate() { if i > 0 { o.push(','); } refs(o, r); }
            o.push_str("),.UNSPECIFIED.,.F.,.F.,.F.");
            if rational { o.push_str(") B_SPLINE_SURFACE_WITH_KNOTS("); } else { o.push(','); }
            ints(o, um); o.push(','); ints(o, vm); o.push(','); reals(o, uk); o.push(','); reals(o, vk); o.push_str(",.UNSPECIFIED.");
            if rational {
                o.push_str(") GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE((");
                for (i, r) in w.chunks(nv).enumerate() { if i > 0 { o.push(','); } reals(o, r); }
                o.push_str(")) REPRESENTATION_ITEM('') SURFACE())");
            } else { o.push(')'); }
        }
        Ent::Plane(a) => { let _ = write!(o, "PLANE('',#{a})"); }
        Ent::Cylinder(a, r) => { let _ = write!(o, "CYLINDRICAL_SURFACE('',#{a},"); real(o, *r); o.push(')'); }
        Ent::Cone(a, angle) => { let _ = write!(o, "CONICAL_SURFACE('',#{a},0.,"); real(o, *angle); o.push(')'); }
        Ent::Sphere(a, r) => { let _ = write!(o, "SPHERICAL_SURFACE('',#{a},"); real(o, *r); o.push(')'); }
        Ent::Torus(a, big, r) => { let _ = write!(o, "TOROIDAL_SURFACE('',#{a},"); real(o, *big); o.push(','); real(o, *r); o.push(')'); }
        Ent::Extrusion(c, v) => { let _ = write!(o, "SURFACE_OF_LINEAR_EXTRUSION('',#{c},#{v})"); }
        Ent::Revolution(c, a) => { let _ = write!(o, "SURFACE_OF_REVOLUTION('',#{c},#{a})"); }
        Ent::Vertex(p) => { let _ = write!(o, "VERTEX_POINT('',#{p})"); }
        Ent::EdgeCurve { v, c, same } => { let _ = write!(o, "EDGE_CURVE('',#{},#{},#{c},{})", v[0], v[1], flag(*same)); }
        Ent::OrientedEdge(e, sense) => { let _ = write!(o, "ORIENTED_EDGE('',*,*,#{e},{})", flag(*sense)); }
        Ent::Loop(es) => { o.push_str("EDGE_LOOP('',"); refs(o, es); o.push(')'); }
        Ent::Bound { lp, outer } => { let _ = write!(o, "{}('',#{lp},.T.)", if *outer { "FACE_OUTER_BOUND" } else { "FACE_BOUND" }); }
        Ent::Face { bounds, s, same } => { o.push_str("ADVANCED_FACE('',"); refs(o, bounds); let _ = write!(o, ",#{s},{})", flag(*same)); }
        Ent::Raw(s) => o.push_str(s),
    }
}
