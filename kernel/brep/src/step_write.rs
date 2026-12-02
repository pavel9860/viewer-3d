//! STEP (ISO 10303-21) writer: a `Body` as AP242 (or AP214) exact B-rep in millimetres.
//!
//! Every surface and curve a body holds is written in its own closed form (`Surf::kind`, `Crv::kind`): planes, the
//! quadrics, B-spline surfaces and curves (a polyline as a degree-1 spline), extrusions and revolutions, conics
//! (written by their principal axes). Placements are folded into the written coordinates. What has no closed form
//! (`Opaque`) is fitted by a spline within `Options::fit_tol` and listed in the `Losses` with the measured
//! deviation; nothing is approximated without an entry there. Floats are the shortest text that reads back to the
//! same bits, entity numbers follow the order of first use: the bytes depend on the body only.
use crate::convert::{conic_axes, polyline_spline};
use crate::fit::{fit_curve, fit_surface, Losses};
use crate::geom::*;
use crate::nurbs::{BspC, BspS, Crv, CrvKind, Form};
use crate::topo::*;
use crate::fxhash::FxMap;
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Schema { Ap242, Ap214 }

#[derive(Clone, Debug)]
pub struct Options {
    /// product and shape name
    pub name: String,
    pub schema: Schema,
    /// FILE_NAME time stamp; fixed by default so equal bodies give equal bytes
    pub time: String,
    /// largest distance a fitted spline may keep from its source (model units)
    pub fit_tol: f64,
}
impl Default for Options {
    fn default() -> Self { Options { name: "part".into(), schema: Schema::Ap242, time: "1970-01-01T00:00:00".into(), fit_tol: 1e-6 } }
}

pub struct Written { pub bytes: Vec<u8>, pub losses: Losses, pub entities: usize }

pub fn write(b: &Body, o: &Options) -> Result<Written, String> {
    let mut w = W { b, o, s: String::with_capacity(1 << 16), n: 0, bad: false, seen: FxMap::default(), tmp: String::new(), verts: vec![None; b.vertices.len()], edges: vec![None; b.edges.len()], losses: Losses::default() };
    let items = w.shells()?;
    if w.bad { return Err("a coordinate is not finite".into()); }
    let data = std::mem::take(&mut w.s);
    let mut out = String::with_capacity(data.len() + 4096);
    header(&mut out, o);
    out.push_str("DATA;\n");
    out.push_str(&data);
    w.s = out;
    w.product(&items);
    if w.bad { return Err("a coordinate is not finite".into()); }
    w.s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(Written { bytes: w.s.into_bytes(), losses: w.losses, entities: w.n as usize })
}

/// quoted STEP string: quotes and backslashes doubled, other than ASCII as \X2\ UTF-16 \X0\
fn string(o: &mut String, s: &str) {
    o.push('\'');
    let mut hex = String::new();
    let flush = |o: &mut String, hex: &mut String| if !hex.is_empty() { o.push_str("\\X2\\"); o.push_str(hex); o.push_str("\\X0\\"); hex.clear(); };
    for c in s.chars() {
        if c.is_ascii() && !c.is_ascii_control() { flush(o, &mut hex); if c == '\'' || c == '\\' { o.push(c); } o.push(c); }
        else { let mut u = [0u16; 2]; for x in c.encode_utf16(&mut u) { let _ = write!(hex, "{x:04X}"); } }
    }
    flush(o, &mut hex);
    o.push('\'');
}

fn header(o: &mut String, opt: &Options) {
    o.push_str("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((");
    string(o, &opt.name);
    o.push_str("),'2;1');\nFILE_NAME(");
    string(o, &opt.name);
    o.push(',');
    string(o, &opt.time);
    o.push_str(",(''),(''),'brep','brep kernel','');\nFILE_SCHEMA((");
    o.push_str(match opt.schema {
        Schema::Ap242 => "'AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'",
        Schema::Ap214 => "'AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'",
    });
    o.push_str("));\nENDSEC;\n");
}

/// shortest text of `x` that reads back to the same bits, in STEP's real syntax
fn real(o: &mut String, x: f64, bad: &mut bool) {
    if !x.is_finite() { *bad = true; o.push_str("0."); return; }
    let x = if x == 0.0 { 0.0 } else { x };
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

struct W<'a> {
    b: &'a Body,
    o: &'a Options,
    s: String,
    /// last entity number
    n: u32,
    bad: bool,
    /// geometry instances by their text: equal values are one instance, however the body shares them
    seen: FxMap<String, u32>,
    tmp: String,
    verts: Vec<Option<u32>>,
    edges: Vec<Option<u32>>,
    losses: Losses,
}

/// the body's solids and surface models, per shell group
struct Items { solids: Vec<u32>, surfaces: Vec<u32> }

impl W<'_> {
    /// one instance `#n=<f writes the text>;`
    fn ent(&mut self, f: impl FnOnce(&mut String, &mut bool)) -> u32 {
        self.n += 1;
        let _ = write!(self.s, "#{}=", self.n);
        f(&mut self.s, &mut self.bad);
        self.s.push_str(";\n");
        self.n
    }
    /// a geometry instance, shared with an earlier one of the same text
    fn geo(&mut self, f: impl FnOnce(&mut String, &mut bool)) -> u32 {
        let mut t = std::mem::take(&mut self.tmp);
        t.clear();
        f(&mut t, &mut self.bad);
        let id = match self.seen.get(t.as_str()) {
            Some(&i) => i,
            None => { self.n += 1; let _ = writeln!(self.s, "#{}={t};", self.n); self.seen.insert(t.clone(), self.n); self.n }
        };
        self.tmp = t;
        id
    }
    fn reals(o: &mut String, v: &[f64], bad: &mut bool) {
        o.push('(');
        for (i, &x) in v.iter().enumerate() { if i > 0 { o.push(','); } real(o, x, bad); }
        o.push(')');
    }
    fn refs(o: &mut String, v: &[u32]) {
        o.push('(');
        for (i, x) in v.iter().enumerate() { if i > 0 { o.push(','); } let _ = write!(o, "#{x}"); }
        o.push(')');
    }
    fn ints<T: std::fmt::Display>(o: &mut String, v: &[T]) {
        o.push('(');
        for (i, x) in v.iter().enumerate() { if i > 0 { o.push(','); } let _ = write!(o, "{x}"); }
        o.push(')');
    }
    fn point(&mut self, p: V) -> u32 { self.geo(|o, bad| { o.push_str("CARTESIAN_POINT('',"); Self::reals(o, &p, bad); o.push(')'); }) }
    /// the direction the reader will compute back from the text (it normalizes what it reads)
    fn dir(&mut self, d: V) -> u32 { self.dir_raw(canon_dir(d)) }
    fn dir_raw(&mut self, d: V) -> u32 { self.geo(|o, bad| { o.push_str("DIRECTION('',"); Self::reals(o, &d, bad); o.push(')'); }) }
    /// AXIS2_PLACEMENT_3D at `o` with normal `z` and reference direction `x`
    fn axis2(&mut self, o: V, z: V, x: V) -> u32 {
        let (z, x) = canon_axes(z, x);
        let (p, z, x) = (self.point(o), self.dir_raw(z), self.dir_raw(x));
        self.geo(|s, _| { let _ = write!(s, "AXIS2_PLACEMENT_3D('',#{p},#{z},#{x})"); })
    }
    fn vector(&mut self, d: V) -> u32 {
        let (u, m) = canon_vector(d);
        let u = self.dir(u);
        self.geo(|s, bad| { let _ = write!(s, "VECTOR('',#{u},"); real(s, m, bad); s.push(')'); })
    }

    // ------------------------------------------------------------------ curves
    /// the curve `c` after `rg`; `range` is the part of it that is used (the span of a fit)
    fn curve(&mut self, c: &dyn Crv, rg: &Rigid, range: (f64, f64)) -> u32 {
        match c.kind() {
            CrvKind::Form(Form::Line { o, d }) => {
                let (p, v) = (self.point(rg.pt(o)), self.vector(rg.dir(d)));
                self.geo(|s, _| { let _ = write!(s, "LINE('',#{p},#{v})"); })
            }
            CrvKind::Form(Form::Conic { c, x, y, a, b }) => {
                let ax = conic_axes(rg.pt(c), rg.dir(x), rg.dir(y), a, b);
                // the reader rebuilds the conic from the written frame: settle on the frame it reproduces
                let (z, x) = settle_axes(ax.z, ax.x, &|x, y| conic_axes(ax.c, x, y, ax.a, ax.b).z);
                let p = self.axis2(ax.c, z, x);
                self.geo(|s, bad| {
                    if ax.is_circle() { let _ = write!(s, "CIRCLE('',#{p},"); real(s, ax.a, bad); } else { let _ = write!(s, "ELLIPSE('',#{p},"); real(s, ax.a, bad); s.push(','); real(s, ax.b, bad); }
                    s.push(')');
                })
            }
            CrvKind::Bspline(k) => self.spline_curve(k, rg),
            CrvKind::Polyline(p) => self.spline_curve(&polyline_spline(p), rg),
            CrvKind::Placed { c, r, t } => self.curve(c, &rg.after(&Rigid { r: *r, t }), range),
            CrvKind::Opaque => {
                let f = fit_curve(c, range.0.min(range.1), range.0.max(range.1), self.o.fit_tol);
                self.losses.add("curve without closed form fitted by a spline", f.dev);
                self.spline_curve(&f.s, rg)
            }
        }
    }
    fn spline_curve(&mut self, k: &BspC, rg: &Rigid) -> u32 {
        let pts: Vec<u32> = k.cp.iter().map(|q| self.point(rg.pt([q[0] / q[3], q[1] / q[3], q[2] / q[3]]))).collect();
        let (mults, knots) = compress(&k.k);
        let w: Vec<f64> = k.cp.iter().map(|q| q[3]).collect();
        let rational = w.iter().any(|&x| x != 1.0);
        self.geo(|s, bad| {
            if rational { s.push_str("(BOUNDED_CURVE() B_SPLINE_CURVE("); } else { s.push_str("B_SPLINE_CURVE_WITH_KNOTS('',"); }
            let _ = write!(s, "{},", k.p);
            Self::refs(s, &pts);
            s.push_str(",.UNSPECIFIED.,.F.,.F.");
            if rational { s.push_str(") B_SPLINE_CURVE_WITH_KNOTS("); } else { s.push(','); }
            Self::ints(s, &mults);
            s.push(',');
            Self::reals(s, &knots, bad);
            s.push_str(",.UNSPECIFIED.");
            if rational { s.push_str(") CURVE() GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE("); Self::reals(s, &w, bad); s.push_str(") REPRESENTATION_ITEM(''))"); } else { s.push(')'); }
        })
    }

    // ------------------------------------------------------------------ surfaces
    /// the surface `s` after `rg`, and whether faces on it reverse their sense (the parametrization turned the other
    /// way: a mirrored revolution); `win` gives the window to fit where the surface has no closed form
    fn surface(&mut self, s: &dyn Surf, rg: &Rigid, win: &dyn Fn() -> Option<[f64; 4]>) -> Result<(u32, bool), String> {
        let mirrored = rg.handed() < 0.0;
        let quadric = |this: &mut Self, name: &str, o: V, x: V, y: V, z: V, extra: &[f64]| {
            let (o, x, y, z) = (rg.pt(o), rg.dir(x), rg.dir(y), rg.dir(z));
            let ax = this.axis2(o, z, x);
            let id = this.geo(|s, bad| { let _ = write!(s, "{name}('',#{ax}"); for &e in extra { s.push(','); real(s, e, bad); } s.push(')'); });
            // the surface's own turn about its axis (x towards y) against STEP's (x towards z x x)
            (id, dot(cross(x, y), z) < 0.0)
        };
        Ok(match s.kind() {
            SurfKind::Plane { o, a, b } => {
                let (a, b) = (rg.dir(a), rg.dir(b));
                let (z, x) = settle_axes(cross(a, b), a, &|x, y| cross(x, y));
                let ax = self.axis2(rg.pt(o), z, x);
                (self.geo(|s, _| { let _ = write!(s, "PLANE('',#{ax})"); }), false)
            }
            SurfKind::Cylinder { o, x, y, z, r } => quadric(self, "CYLINDRICAL_SURFACE", o, x, y, z, &[r]),
            SurfKind::Cone { apex, x, y, z, t } => quadric(self, "CONICAL_SURFACE", apex, x, y, z, &[0.0, t.abs().atan()]),
            SurfKind::Sphere { c, x, y, z, r } => quadric(self, "SPHERICAL_SURFACE", c, x, y, z, &[r]),
            SurfKind::Torus { c, x, y, z, big, r } => quadric(self, "TOROIDAL_SURFACE", c, x, y, z, &[big, r]),
            SurfKind::Bezier(z) => {
                let cp = (0..4).map(|i| (0..4).map(|j| { let q = z.cp[i * 4 + j]; [q[0], q[1], q[2], 1.0] }).collect()).collect();
                let k = BspS { pu: 3, pv: 3, ku: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], kv: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], cp };
                (self.spline_surface(&k, rg), false)
            }
            SurfKind::Bspline(k) => (self.spline_surface(k, rg), false),
            SurfKind::Extrusion { c, d } => {
                let cv = self.curve(c, rg, c.range());
                let v = self.vector(rg.dir(d));
                (self.geo(|s, _| { let _ = write!(s, "SURFACE_OF_LINEAR_EXTRUSION('',#{cv},#{v})"); }), false)
            }
            SurfKind::Revolution { c, a, z } => {
                let cv = self.curve(c, rg, c.range());
                let (p, d) = (self.point(rg.pt(a)), self.dir(rg.dir(z)));
                let ax = self.geo(|s, _| { let _ = write!(s, "AXIS1_PLACEMENT('',#{p},#{d})"); });
                (self.geo(|s, _| { let _ = write!(s, "SURFACE_OF_REVOLUTION('',#{cv},#{ax})"); }), mirrored)
            }
            SurfKind::Placed { s, r, t } => return self.surface(s, &rg.after(&Rigid { r: *r, t }), win),
            SurfKind::Opaque => {
                let w = win().ok_or("a surface without closed form has no finite window to fit")?;
                let f = fit_surface(s, w, self.o.fit_tol);
                self.losses.add("surface without closed form fitted by a spline", f.dev);
                (self.spline_surface(&f.s, rg), false)
            }
        })
    }
    fn spline_surface(&mut self, k: &BspS, rg: &Rigid) -> u32 {
        let rows: Vec<Vec<u32>> = k.cp.iter().map(|r| r.iter().map(|q| self.point(rg.pt([q[0] / q[3], q[1] / q[3], q[2] / q[3]]))).collect()).collect();
        let ((um, uk), (vm, vk)) = (compress(&k.ku), compress(&k.kv));
        let rational = k.cp.iter().flatten().any(|q| q[3] != 1.0);
        self.geo(|s, bad| {
            if rational { s.push_str("(BOUNDED_SURFACE() B_SPLINE_SURFACE("); } else { s.push_str("B_SPLINE_SURFACE_WITH_KNOTS('',"); }
            let _ = write!(s, "{},{},(", k.pu, k.pv);
            for (i, r) in rows.iter().enumerate() { if i > 0 { s.push(','); } Self::refs(s, r); }
            s.push_str("),.UNSPECIFIED.,.F.,.F.,.F.");
            if rational { s.push_str(") B_SPLINE_SURFACE_WITH_KNOTS("); } else { s.push(','); }
            Self::ints(s, &um); s.push(','); Self::ints(s, &vm); s.push(',');
            Self::reals(s, &uk, bad); s.push(','); Self::reals(s, &vk, bad);
            s.push_str(",.UNSPECIFIED.");
            if rational {
                s.push_str(") GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE((");
                for (i, r) in k.cp.iter().enumerate() { if i > 0 { s.push(','); } let w: Vec<f64> = r.iter().map(|q| q[3]).collect(); Self::reals(s, &w, bad); }
                s.push_str(")) REPRESENTATION_ITEM('') SURFACE())");
            } else { s.push(')'); }
        })
    }

    // ------------------------------------------------------------------ topology
    fn vertex(&mut self, v: Id<Vertex>) -> u32 {
        if let Some(i) = self.verts[v.ix()] { return i; }
        let p = self.point(self.b.vertices.get(v).p);
        let i = self.ent(|s, _| { let _ = write!(s, "VERTEX_POINT('',#{p})"); });
        self.verts[v.ix()] = Some(i);
        i
    }
    fn edge(&mut self, e: Id<Edge>) -> Result<u32, String> {
        if let Some(i) = self.edges[e.ix()] { return Ok(i); }
        let ed = self.b.edges.get(e);
        let (v0, v1) = (self.vertex(ed.v[0]), self.vertex(ed.v[1]));
        let cv = match &ed.curve {
            Some(c) => self.curve(c.as_ref(), &Rigid::ID, (ed.t[0], ed.t[1])),
            None if ed.v[0] != ed.v[1] => {
                // no curve: the straight edge between the vertices
                let (p, q) = (self.b.vertices.get(ed.v[0]).p, self.b.vertices.get(ed.v[1]).p);
                self.losses.add("edge without a curve written as a line between its vertices", 0.0);
                let (pt, ve) = (self.point(p), self.vector(sub(q, p)));
                self.geo(|s, _| { let _ = write!(s, "LINE('',#{pt},#{ve})"); })
            }
            None => return Err(format!("edge #{} has no curve and equal end vertices", e.0)),
        };
        // the curve runs from the start vertex to the end vertex when its parameter grows
        let same = ed.curve.is_none() || ed.t[1] >= ed.t[0];
        let i = self.ent(|s, _| { let _ = write!(s, "EDGE_CURVE('',#{v0},#{v1},#{cv},{})", if same { ".T." } else { ".F." }); });
        self.edges[e.ix()] = Some(i);
        Ok(i)
    }
    /// the face, its loops reversed (and its sense) when `reverse`
    fn face(&mut self, f: Id<Face>, reverse: bool) -> Result<u32, String> {
        let fc = self.b.faces.get(f);
        let b = self.b;
        let (sid, flip) = self.surface(fc.surface.as_ref(), &Rigid::ID, &|| window(b, f))?;
        let mut bounds = vec![];
        for (k, l) in fc.loops.iter().enumerate() {
            let mut oes = vec![];
            let cs = &self.b.loops.get(*l).coedges;
            let order: Vec<Id<Coedge>> = if reverse { cs.iter().rev().copied().collect() } else { cs.clone() };
            for c in order {
                let ce = self.b.coedges.get(c);
                let e = self.edge(ce.edge)?;
                let sense = ce.sense != reverse;
                oes.push(self.ent(|s, _| { let _ = write!(s, "ORIENTED_EDGE('',*,*,#{e},{})", if sense { ".T." } else { ".F." }); }));
            }
            let lp = self.ent(|s, _| { s.push_str("EDGE_LOOP('',"); Self::refs(s, &oes); s.push(')'); });
            bounds.push(self.ent(|s, _| { let _ = write!(s, "{}('',#{lp},.T.)", if k == 0 { "FACE_OUTER_BOUND" } else { "FACE_BOUND" }); }));
        }
        if bounds.is_empty() { return Err(format!("face #{} has no loop", f.0)); }
        let sense = fc.sense ^ flip ^ reverse;
        Ok(self.ent(|s, _| { s.push_str("ADVANCED_FACE('',"); Self::refs(s, &bounds); let _ = write!(s, ",#{sid},{})", if sense { ".T." } else { ".F." }); }))
    }
    /// solids and surface models of the body. A closed shell of negative enclosed volume is a void of the smallest
    /// positive shell whose box holds it.
    fn shells(&mut self) -> Result<Items, String> {
        let b = self.b;
        let ids: Vec<Id<Shell>> = b.shells.ids().collect();
        let closed: Vec<Id<Shell>> = ids.iter().copied().filter(|&s| b.shells.get(s).closed).collect();
        let boxes: HashMap<Id<Shell>, [f64; 6]> = closed.iter().map(|&s| (s, self.shell_box(s))).collect();
        // volumes decide only where there are several closed shells
        let neg: Vec<bool> = if closed.len() > 1 { closed.iter().map(|&s| crate::mesh::volume(b, &b.shells.get(s).faces).0 < 0.0).collect() } else { vec![false; closed.len()] };
        let outers: Vec<Id<Shell>> = closed.iter().zip(&neg).filter(|(_, &n)| !n).map(|(&s, _)| s).collect();
        let size = |s: &Id<Shell>| { let b = boxes[s]; (b[3] - b[0]) * (b[4] - b[1]) * (b[5] - b[2]) };
        let mut voids: HashMap<Id<Shell>, Vec<Id<Shell>>> = HashMap::new();
        let mut loose: Vec<Id<Shell>> = vec![];
        for (s, _) in closed.iter().zip(&neg).filter(|(_, &n)| n) {
            let inside = |o: &&Id<Shell>| (0..3).all(|k| boxes[o][k] <= boxes[s][k] && boxes[s][k + 3] <= boxes[o][k + 3]);
            match outers.iter().filter(inside).min_by(|a, c| size(a).total_cmp(&size(c))) {
                Some(&o) => voids.entry(o).or_default().push(*s),
                None => { self.losses.add("void shell without an enclosing shell written as a solid", 0.0); loose.push(*s); }
            }
        }
        let mut items = Items { solids: vec![], surfaces: vec![] };
        for &s in &ids {
            let sh = b.shells.get(s);
            if sh.closed && neg[closed.iter().position(|&c| c == s).unwrap()] && !loose.contains(&s) { continue; }
            let faces = self.shell_faces(s, false)?;
            if !sh.closed {
                let shell = self.ent(|o, _| { o.push_str("OPEN_SHELL('',"); Self::refs(o, &faces); o.push(')'); });
                items.surfaces.push(self.ent(|o, _| { let _ = write!(o, "SHELL_BASED_SURFACE_MODEL('',(#{shell}))"); }));
                continue;
            }
            let shell = self.ent(|o, _| { o.push_str("CLOSED_SHELL('',"); Self::refs(o, &faces); o.push(')'); });
            let name = if items.solids.is_empty() { self.o.name.clone() } else { format!("{}_{}", self.o.name, items.solids.len()) };
            let mine = voids.remove(&s).unwrap_or_default();
            let mut vs = vec![];
            for v in mine {
                // the void's faces face the cavity; STEP lists the shell with outward faces, turned by the orientation flag
                let faces = self.shell_faces(v, true)?;
                let cs = self.ent(|o, _| { o.push_str("CLOSED_SHELL('',"); Self::refs(o, &faces); o.push(')'); });
                vs.push(self.ent(|o, _| { let _ = write!(o, "ORIENTED_CLOSED_SHELL('',*,#{cs},.F.)"); }));
            }
            items.solids.push(self.ent(|o, _| {
                if vs.is_empty() { o.push_str("MANIFOLD_SOLID_BREP("); string(o, &name); let _ = write!(o, ",#{shell})"); }
                else { o.push_str("BREP_WITH_VOIDS("); string(o, &name); let _ = write!(o, ",#{shell},"); Self::refs(o, &vs); o.push(')'); }
            }));
        }
        let mut seen = vec![false; b.faces.len()];
        for f in b.shell_faces() { seen[f.ix()] = true; }
        let stray = seen.iter().filter(|&&x| !x).count();
        for _ in 0..stray { self.losses.add("face outside every shell left out", 0.0); }
        Ok(items)
    }
    fn shell_faces(&mut self, s: Id<Shell>, reverse: bool) -> Result<Vec<u32>, String> {
        let faces = self.b.shells.get(s).faces.clone();
        faces.into_iter().map(|f| self.face(f, reverse)).collect()
    }
    fn shell_box(&self, s: Id<Shell>) -> [f64; 6] {
        let mut bb = [f64::MAX, f64::MAX, f64::MAX, f64::MIN, f64::MIN, f64::MIN];
        for &f in &self.b.shells.get(s).faces { for ce in self.b.face_coedges(f) { for v in self.b.edges.get(ce.edge).v { let p = self.b.vertices.get(v).p; for k in 0..3 { bb[k] = bb[k].min(p[k]); bb[k + 3] = bb[k + 3].max(p[k]); } } } }
        bb
    }

    /// product structure and the shape representation holding `items`
    fn product(&mut self, items: &Items) {
        let ap242 = self.o.schema == Schema::Ap242;
        let name = self.o.name.clone();
        let (ctx_name, proto, year) = if ap242 { ("managed model based 3d engineering", "ap242_managed_model_based_3d_engineering", 2014) } else { ("core data for automotive mechanical design processes", "automotive_design", 2000) };
        let ac = self.ent(|o, _| { o.push_str("APPLICATION_CONTEXT("); string(o, ctx_name); o.push(')'); });
        self.ent(|o, _| { o.push_str("APPLICATION_PROTOCOL_DEFINITION('international standard',"); string(o, proto); let _ = write!(o, ",{year},#{ac})"); });
        let pc = self.ent(|o, _| { let _ = write!(o, "PRODUCT_CONTEXT('',#{ac},'mechanical')"); });
        let pr = self.ent(|o, _| { o.push_str("PRODUCT("); string(o, &name); o.push(','); string(o, &name); let _ = write!(o, ",'',(#{pc}))"); });
        self.ent(|o, _| { let _ = write!(o, "PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#{pr}))"); });
        let pf = self.ent(|o, _| { let _ = write!(o, "PRODUCT_DEFINITION_FORMATION('','',#{pr})"); });
        let dc = self.ent(|o, _| { let _ = write!(o, "PRODUCT_DEFINITION_CONTEXT('part definition',#{ac},'design')"); });
        let pd = self.ent(|o, _| { let _ = write!(o, "PRODUCT_DEFINITION('design','',#{pf},#{dc})"); });
        let pds = self.ent(|o, _| { let _ = write!(o, "PRODUCT_DEFINITION_SHAPE('','',#{pd})"); });
        // units: millimetre, radian, steradian; the model tolerance as the uncertainty
        let (len, ang, sol) = (self.ent(|o, _| o.push_str("(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.))")),
            self.ent(|o, _| o.push_str("(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.))")),
            self.ent(|o, _| o.push_str("(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT())")));
        let tol = self.b.tol.max(1e-12);
        let unc = self.ent(|o, bad| { o.push_str("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE("); real(o, tol, bad); let _ = write!(o, "),#{len},'distance_accuracy_value','')"); });
        let ctx = self.ent(|o, _| { let _ = write!(o, "(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{len},#{ang},#{sol})) REPRESENTATION_CONTEXT('',''))"); });
        let place = self.axis2([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let mut reps = vec![];
        if !items.solids.is_empty() || items.surfaces.is_empty() {
            let mut it = vec![place];
            it.extend(&items.solids);
            reps.push(self.ent(|o, _| { o.push_str("ADVANCED_BREP_SHAPE_REPRESENTATION("); string(o, &name); o.push(','); Self::refs(o, &it); let _ = write!(o, ",#{ctx})"); }));
        }
        if !items.surfaces.is_empty() {
            let mut it = vec![place];
            it.extend(&items.surfaces);
            reps.push(self.ent(|o, _| { o.push_str("MANIFOLD_SURFACE_SHAPE_REPRESENTATION("); string(o, &name); o.push(','); Self::refs(o, &it); let _ = write!(o, ",#{ctx})"); }));
        }
        for r in reps { self.ent(|o, _| { let _ = write!(o, "SHAPE_DEFINITION_REPRESENTATION(#{pds},#{r})"); }); }
    }
}

/// parameter window of a face's surface from its boundary: the surface's own domain when that is small, else the
/// box of the boundary points' parameters (5 % wider)
fn window(b: &Body, f: Id<Face>) -> Option<[f64; 4]> {
    let fc = b.faces.get(f);
    let d = fc.surface.dom();
    if d.iter().all(|x| x.abs() < 1e6) { return Some(d); }
    let mut bb = [f64::MAX, f64::MIN, f64::MAX, f64::MIN];
    for ce in b.face_coedges(f) {
        let ed = b.edges.get(ce.edge);
        let pts = ed.curve.as_ref().map_or_else(|| ed.v.map(|v| b.vertices.get(v).p).to_vec(), |c| (0..=8).map(|k| c.point(ed.t[0] + (ed.t[1] - ed.t[0]) * k as f64 / 8.0)).collect());
        for p in pts { let q = fc.surface.uv_of(p); bb = [bb[0].min(q[0]), bb[1].max(q[0]), bb[2].min(q[1]), bb[3].max(q[1])]; }
    }
    if !bb.iter().all(|x| x.is_finite()) { return None; }
    let (pu, pv) = (0.05 * (bb[1] - bb[0]) + 1e-9, 0.05 * (bb[3] - bb[2]) + 1e-9);
    Some([bb[0] - pu, bb[1] + pu, bb[2] - pv, bb[3] + pv])
}


/// A vector the reader normalizes again comes back as the same bits only when it is a fixed point of `unit`.
fn canon_dir(d: V) -> V {
    let mut u = unit(d);
    for _ in 0..8 { let n = unit(u); if n == u { break; } u = n; }
    u
}
/// the placement (normal, reference direction) as the reader rebuilds it from the text: normalized, the reference
/// direction cleared of the normal and normalized again; settled where that returns what was written
fn canon_axes(z: V, x: V) -> (V, V) {
    let z = canon_dir(z);
    let read = |x: V| { let xr = unit(x); unit(sub(xr, mulv(z, dot(xr, z)))) };
    let mut x = read(x);
    for _ in 0..8 { let n = read(x); if n == x { break; } x = n; }
    (z, x)
}
/// `canon_axes` repeated until the frame the reader rebuilds from the text (reference direction, and the third axis
/// as the normal crossed with it) gives back the same normal by `derive` (a plane's normal from its two axes)
fn settle_axes(z: V, x: V, derive: &dyn Fn(V, V) -> V) -> (V, V) {
    let (mut z, mut x) = canon_axes(z, x);
    for _ in 0..6 {
        let n = canon_axes(derive(x, cross(z, x)), x);
        if n == (z, x) { break; }
        (z, x) = n;
    }
    (z, x)
}
/// direction and length of a vector as the reader rebuilds it (unit direction times length), settled the same way
fn canon_vector(d: V) -> (V, f64) {
    let mut d = d;
    let mut cur = (canon_dir(d), norm(d));
    for _ in 0..6 {
        d = mulv(cur.0, cur.1);
        let n = (canon_dir(d), norm(d));
        if n == cur { break; }
        cur = n;
    }
    cur
}

/// multiplicities and distinct values of a knot vector (equal knots are exactly equal)
fn compress(k: &[f64]) -> (Vec<usize>, Vec<f64>) {
    let (mut m, mut v): (Vec<usize>, Vec<f64>) = (vec![], vec![]);
    for &x in k { if v.last() == Some(&x) { *m.last_mut().unwrap() += 1; } else { m.push(1); v.push(x); } }
    (m, v)
}
