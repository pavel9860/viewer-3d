//! STEP (ISO 10303-21) writer: a `Body` as AP242 (or AP214) exact B-rep in millimetres.
//!
//! Every surface and curve a body holds is written in its own closed form (`Surf::kind`, `Crv::kind`): planes, the
//! quadrics, B-spline surfaces and curves (a polyline as a degree-1 spline), extrusions and revolutions, conics
//! (written by their principal axes). Placements are folded into the written coordinates. What has no closed form
//! (`Opaque`) is fitted by a spline within `Options::fit_tol` and listed in the `Losses` with the measured
//! deviation; nothing is approximated without an entry there. Floats are the shortest text that reads back to the
//! same bits, entity numbers follow the order of first use: the bytes depend on the body only, not on the number
//! of workers.
use kcore::dmath::Det;
use crate::convert::{conic_axes, euclid, polyline_spline};
use crate::fit::{fit_curve, fit_surface, Losses};
use crate::geom::*;
use crate::nurbs::{BspC, BspS, Crv, CrvKind, Form};
use crate::step_ent::{real, Ent, Table};
use crate::topo::*;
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
    /// threads that render the text (the bytes do not depend on it)
    pub workers: usize,
}
impl Default for Options {
    fn default() -> Self { Options { name: "part".into(), schema: Schema::Ap242, time: "1970-01-01T00:00:00".into(), fit_tol: 1e-6, workers: 4 } }
}

pub struct Written { pub bytes: Vec<u8>, pub losses: Losses, pub entities: usize }

pub fn write(b: &Body, o: &Options) -> Result<Written, String> {
    let mut w = W { b, o, t: Table::default(), verts: vec![None; b.vertices.len()], edges: vec![None; b.edges.len()], losses: Losses::default() };
    let items = w.shells()?;
    w.product(&items);
    if w.t.bad { return Err("a coordinate is not finite".into()); }
    let mut out = String::new();
    header(&mut out, o);
    out.push_str("DATA;\n");
    out.push_str(&w.t.render(o.workers));
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(Written { bytes: out.into_bytes(), losses: w.losses, entities: w.t.len() })
}

/// quoted STEP string: quotes and backslashes doubled, other than ASCII as \X2\ UTF-16 \X0\
fn string(s: &str) -> String {
    let mut o = String::from("'");
    let mut hex = String::new();
    let flush = |o: &mut String, hex: &mut String| if !hex.is_empty() { o.push_str("\\X2\\"); o.push_str(hex); o.push_str("\\X0\\"); hex.clear(); };
    for c in s.chars() {
        if c.is_ascii() && !c.is_ascii_control() { flush(&mut o, &mut hex); if c == '\'' || c == '\\' { o.push(c); } o.push(c); }
        else { let mut u = [0u16; 2]; for x in c.encode_utf16(&mut u) { let _ = write!(hex, "{x:04X}"); } }
    }
    flush(&mut o, &mut hex);
    o.push('\'');
    o
}

fn header(o: &mut String, opt: &Options) {
    let _ = write!(o, "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(({}),'2;1');\nFILE_NAME({},{},(''),(''),'brep','brep kernel','');\nFILE_SCHEMA((", string(&opt.name), string(&opt.name), string(&opt.time));
    o.push_str(match opt.schema {
        Schema::Ap242 => "'AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'",
        Schema::Ap214 => "'AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'",
    });
    o.push_str("));\nENDSEC;\n");
}

struct W<'a> {
    b: &'a Body,
    o: &'a Options,
    t: Table,
    verts: Vec<Option<u32>>,
    edges: Vec<Option<u32>>,
    losses: Losses,
}

/// the body's solids and surface models
struct Items { solids: Vec<u32>, surfaces: Vec<u32> }

fn refs(v: &[u32]) -> String { let mut s = String::from("("); for (i, x) in v.iter().enumerate() { if i > 0 { s.push(','); } let _ = write!(s, "#{x}"); } s.push(')'); s }

impl W<'_> {
    fn point(&mut self, p: V) -> u32 { let p = self.t.rs(p); self.t.geo(Ent::Point(p)) }
    /// the direction the reader will compute back from the text (it normalizes what it reads)
    fn dir(&mut self, d: V) -> u32 { self.dir_raw(canon_dir(d)) }
    fn dir_raw(&mut self, d: V) -> u32 { let d = self.t.rs(d); self.t.geo(Ent::Dir(d)) }
    /// AXIS2_PLACEMENT_3D at `o` with normal `z` and reference direction `x`
    fn axis2(&mut self, o: V, z: V, x: V) -> u32 {
        let (z, x) = canon_axes(z, x);
        let (p, z, x) = (self.point(o), self.dir_raw(z), self.dir_raw(x));
        self.t.geo(Ent::Axis2 { p, z, x })
    }
    fn vector(&mut self, d: V) -> u32 {
        let (u, m) = canon_vector(d);
        let (u, m) = (self.dir(u), self.t.r(m));
        self.t.geo(Ent::Vector(u, m))
    }

    // ------------------------------------------------------------------ curves
    /// the curve `c` after `rg`; `range` is the part of it that is used (the span of a fit)
    fn curve(&mut self, c: &dyn Crv, rg: &Rigid, range: (f64, f64)) -> u32 {
        match c.kind() {
            CrvKind::Form(Form::Line { o, d }) => {
                let (p, v) = (self.point(rg.pt(o)), self.vector(rg.dir(d)));
                self.t.geo(Ent::Line { p, v })
            }
            CrvKind::Form(Form::Conic { c, x, y, a, b }) => {
                let ax = conic_axes(rg.pt(c), rg.dir(x), rg.dir(y), a, b);
                // the reader rebuilds the conic from the written frame: settle on the frame it reproduces
                let (z, x) = settle_axes(ax.z, ax.x, &|x, y| conic_axes(ax.c, x, y, ax.a, ax.b).z);
                let p = self.axis2(ax.c, z, x);
                let a = self.t.r(ax.a);
                if ax.is_circle() { self.t.geo(Ent::Circle { ax: p, r: a }) } else { let b = self.t.r(ax.b); self.t.geo(Ent::Ellipse { ax: p, a, b }) }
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
        let pts: Vec<u32> = k.cp.iter().map(|q| self.point(rg.pt(euclid(q)))).collect();
        let (mults, knots) = compress(&k.k);
        let knots = knots.into_iter().map(|x| self.t.r(x)).collect();
        let w = if k.cp.iter().any(|q| q[3] != 1.0) { k.cp.iter().map(|q| self.t.r(q[3])).collect() } else { vec![] };
        self.t.geo(Ent::BCurve { deg: k.p as u32, pts, mults, knots, w })
    }

    // ------------------------------------------------------------------ surfaces
    /// the surface `s` after `rg`, and whether faces on it reverse their sense (the parametrization turned the other
    /// way: a mirrored revolution); `win` gives the window to fit where the surface has no closed form
    fn surface(&mut self, s: &dyn Surf, rg: &Rigid, win: &dyn Fn() -> Option<[f64; 4]>) -> Result<(u32, bool), String> {
        let mirrored = rg.handed() < 0.0;
        // a quadric by its frame; its own turn about the axis (x towards y) against STEP's (x towards z x x) tells the sense
        let frame = |this: &mut Self, o: V, x: V, y: V, z: V| {
            let (o, x, y, z) = (rg.pt(o), rg.dir(x), rg.dir(y), rg.dir(z));
            (this.axis2(o, z, x), dot(cross(x, y), z) < 0.0)
        };
        Ok(match s.kind() {
            SurfKind::Plane { o, a, b } => {
                let (a, b) = (rg.dir(a), rg.dir(b));
                let (z, x) = settle_axes(cross(a, b), a, &|x, y| cross(x, y));
                let ax = self.axis2(rg.pt(o), z, x);
                (self.t.geo(Ent::Plane(ax)), false)
            }
            SurfKind::Cylinder { o, x, y, z, r } => { let (ax, f) = frame(self, o, x, y, z); let r = self.t.r(r); (self.t.geo(Ent::Cylinder(ax, r)), f) }
            SurfKind::Cone { apex, x, y, z, t } => { let (ax, f) = frame(self, apex, x, y, z); let a = self.t.r(t.abs().datan()); (self.t.geo(Ent::Cone(ax, a)), f) }
            SurfKind::Sphere { c, x, y, z, r } => { let (ax, f) = frame(self, c, x, y, z); let r = self.t.r(r); (self.t.geo(Ent::Sphere(ax, r)), f) }
            SurfKind::Torus { c, x, y, z, big, r } => { let (ax, f) = frame(self, c, x, y, z); let (big, r) = (self.t.r(big), self.t.r(r)); (self.t.geo(Ent::Torus(ax, big, r)), f) }
            SurfKind::Bezier(z) => {
                let cp = (0..4).map(|i| (0..4).map(|j| { let q = z.cp[i * 4 + j]; [q[0], q[1], q[2], 1.0] }).collect()).collect();
                let k = BspS { pu: 3, pv: 3, ku: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], kv: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], cp };
                (self.spline_surface(&k, rg), false)
            }
            SurfKind::Bspline(k) => (self.spline_surface(k, rg), false),
            SurfKind::Extrusion { c, d } => {
                let cv = self.curve(c, rg, c.range());
                let v = self.vector(rg.dir(d));
                (self.t.geo(Ent::Extrusion(cv, v)), false)
            }
            SurfKind::Revolution { c, a, z } => {
                let cv = self.curve(c, rg, c.range());
                let (p, d) = (self.point(rg.pt(a)), self.dir(rg.dir(z)));
                let ax = self.t.geo(Ent::Axis1 { p, d });
                (self.t.geo(Ent::Revolution(cv, ax)), mirrored)
            }
            SurfKind::Placed { s, r, t } => return self.surface(s, &rg.after(&Rigid { r: *r, t }), win),
            SurfKind::Opaque | SurfKind::TorusScaled { .. } => {
                let w = win().ok_or("a surface without closed form has no finite window to fit")?;
                let f = fit_surface(s, w, self.o.fit_tol);
                self.losses.add("surface without closed form fitted by a spline", f.dev);
                (self.spline_surface(&f.s, rg), false)
            }
        })
    }
    fn spline_surface(&mut self, k: &BspS, rg: &Rigid) -> u32 {
        let pts: Vec<u32> = k.cp.iter().flatten().map(|q| self.point(rg.pt(euclid(q)))).collect();
        let ((um, uk), (vm, vk)) = (compress(&k.ku), compress(&k.kv));
        let (uk, vk) = (uk.into_iter().map(|x| self.t.r(x)).collect(), vk.into_iter().map(|x| self.t.r(x)).collect());
        let w = if k.cp.iter().flatten().any(|q| q[3] != 1.0) { k.cp.iter().flatten().map(|q| self.t.r(q[3])).collect() } else { vec![] };
        self.t.geo(Ent::BSurf { pu: k.pu as u32, pv: k.pv as u32, nv: k.cp[0].len() as u32, pts, um, vm, uk, vk, w })
    }

    // ------------------------------------------------------------------ topology
    fn vertex(&mut self, v: Id<Vertex>) -> u32 {
        if let Some(i) = self.verts[v.ix()] { return i; }
        let p = self.point(self.b.vertices.get(v).p);
        let i = self.t.add(Ent::Vertex(p));
        self.verts[v.ix()] = Some(i);
        i
    }
    fn edge(&mut self, e: Id<Edge>) -> Result<u32, String> {
        if let Some(i) = self.edges[e.ix()] { return Ok(i); }
        let ed = self.b.edges.get(e);
        let v = [self.vertex(ed.v[0]), self.vertex(ed.v[1])];
        let c = match &ed.curve {
            Some(c) => self.curve(c.as_ref(), &Rigid::ID, (ed.t[0], ed.t[1])),
            None if ed.v[0] != ed.v[1] => {
                // no curve: the straight edge between the vertices
                let (p, q) = (self.b.vertices.get(ed.v[0]).p, self.b.vertices.get(ed.v[1]).p);
                self.losses.add("edge without a curve written as a line between its vertices", 0.0);
                let (p, vec) = (self.point(p), self.vector(sub(q, p)));
                self.t.geo(Ent::Line { p, v: vec })
            }
            None => return Err(format!("edge #{} has no curve and equal end vertices", e.0)),
        };
        // the curve runs from the start vertex to the end vertex when its parameter grows
        let i = self.t.add(Ent::EdgeCurve { v, c, same: ed.curve.is_none() || ed.t[1] >= ed.t[0] });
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
            let cs = &self.b.loops.get(*l).coedges;
            let order: Vec<Id<Coedge>> = if reverse { cs.iter().rev().copied().collect() } else { cs.clone() };
            let mut oes = vec![];
            for c in order {
                let ce = self.b.coedges.get(c);
                let e = self.edge(ce.edge)?;
                oes.push(self.t.add(Ent::OrientedEdge(e, ce.sense != reverse)));
            }
            let lp = self.t.add(Ent::Loop(oes));
            bounds.push(self.t.add(Ent::Bound { lp, outer: k == 0 }));
        }
        if bounds.is_empty() { return Err(format!("face #{} has no loop", f.0)); }
        Ok(self.t.add(Ent::Face { bounds, s: sid, same: fc.sense ^ flip ^ reverse }))
    }

    /// solids and surface models of the body. A closed shell of negative enclosed volume is a void of the smallest
    /// positive shell whose box holds it.
    fn shells(&mut self) -> Result<Items, String> {
        let b = self.b;
        let ids: Vec<Id<Shell>> = b.shells.ids().collect();
        let closed: Vec<Id<Shell>> = ids.iter().copied().filter(|&s| b.shells.get(s).closed).collect();
        let boxes: HashMap<Id<Shell>, [f64; 6]> = closed.iter().map(|&s| (s, self.shell_box(s))).collect();
        let inside = |s: &Id<Shell>, o: &Id<Shell>| o != s && (0..3).all(|k| boxes[o][k] <= boxes[s][k] && boxes[s][k + 3] <= boxes[o][k + 3]);
        // only with several closed shells can one be a void
        let neg: Vec<bool> = closed.iter().map(|&s| closed.len() > 1 && !self.faces_outward(s)).collect();
        let outers: Vec<Id<Shell>> = closed.iter().zip(&neg).filter(|&(_, &n)| !n).map(|(&s, _)| s).collect();
        let size = |s: &Id<Shell>| { let b = boxes[s]; (b[3] - b[0]) * (b[4] - b[1]) * (b[5] - b[2]) };
        let mut voids: HashMap<Id<Shell>, Vec<Id<Shell>>> = HashMap::new();
        let mut loose: Vec<Id<Shell>> = vec![];
        for (s, _) in closed.iter().zip(&neg).filter(|&(_, &n)| n) {
            match outers.iter().filter(|o| inside(s, o)).min_by(|a, c| size(a).total_cmp(&size(c))) {
                Some(&o) => voids.entry(o).or_default().push(*s),
                None => { self.losses.add("void shell without an enclosing shell written as a solid", 0.0); loose.push(*s); }
            }
        }
        let mut items = Items { solids: vec![], surfaces: vec![] };
        for &s in &ids {
            let sh = b.shells.get(s);
            let is_void = sh.closed && neg[closed.iter().position(|&c| c == s).unwrap()] && !loose.contains(&s);
            if is_void { continue; }
            let faces = self.shell_faces(s, false)?;
            if !sh.closed {
                let shell = self.t.add(Ent::Raw(format!("OPEN_SHELL('',{})", refs(&faces))));
                items.surfaces.push(self.t.add(Ent::Raw(format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"))));
                continue;
            }
            let shell = self.t.add(Ent::Raw(format!("CLOSED_SHELL('',{})", refs(&faces))));
            let name = string(&if items.solids.is_empty() { self.o.name.clone() } else { format!("{}_{}", self.o.name, items.solids.len()) });
            let mut vs = vec![];
            for v in voids.remove(&s).unwrap_or_default() {
                // the void's faces face the cavity; STEP lists the shell with outward faces, turned by the orientation flag
                let faces = self.shell_faces(v, true)?;
                let cs = self.t.add(Ent::Raw(format!("CLOSED_SHELL('',{})", refs(&faces))));
                vs.push(self.t.add(Ent::Raw(format!("ORIENTED_CLOSED_SHELL('',*,#{cs},.F.)"))));
            }
            items.solids.push(self.t.add(Ent::Raw(if vs.is_empty() { format!("MANIFOLD_SOLID_BREP({name},#{shell})") } else { format!("BREP_WITH_VOIDS({name},#{shell},{})", refs(&vs)) })));
        }
        let mut seen = vec![false; b.faces.len()];
        for f in b.shell_faces() { seen[f.ix()] = true; }
        for _ in seen.iter().filter(|&&x| !x) { self.losses.add("face outside every shell left out", 0.0); }
        Ok(items)
    }
    /// whether the faces of a closed shell face outwards, not into a cavity: at the sampled boundary point farthest in
    /// each of the six axis directions the adjacent faces' normals point that way (with a cavity they point back)
    fn faces_outward(&self, s: Id<Shell>) -> bool {
        let b = self.b;
        // boundary samples with the faces on the edge they lie on
        let mut by_edge: HashMap<Id<Edge>, Vec<Id<Face>>> = HashMap::new();
        for &f in &b.shells.get(s).faces { for ce in b.face_coedges(f) { by_edge.entry(ce.edge).or_default().push(f); } }
        let mut edges: Vec<_> = by_edge.into_iter().collect();
        edges.sort_by_key(|e| e.0 .0);
        let samples: Vec<(V, usize)> = edges.iter().enumerate().flat_map(|(i, (e, _))| {
            let ed = b.edges.get(*e);
            let pts: Vec<V> = ed.curve.as_ref().map_or_else(|| ed.v.map(|v| b.vertices.get(v).p).to_vec(), |c| (0..=6).map(|k| c.point(ed.t[0] + (ed.t[1] - ed.t[0]) * k as f64 / 6.0)).collect());
            pts.into_iter().map(move |p| (p, i))
        }).collect();
        let mut score = 0.0;
        for d in [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
            let Some(&(p, i)) = samples.iter().max_by(|x, y| dot(x.0, d).total_cmp(&dot(y.0, d))) else { continue };
            let n = edges[i].1.iter().fold([0.0; 3], |acc, &f| {
                let fc = b.faces.get(f);
                let uv = fc.surface.uv_of(p);
                let nf = unit(cross(fc.surface.ev(uv[0], uv[1]).u, fc.surface.ev(uv[0], uv[1]).v));
                addv(acc, if fc.sense { nf } else { mulv(nf, -1.0) })
            });
            score += dot(n, d);
        }
        score >= 0.0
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
        let name = string(&self.o.name);
        let (ctx_name, proto, year) = if ap242 { ("managed model based 3d engineering", "ap242_managed_model_based_3d_engineering", 2014) } else { ("core data for automotive mechanical design processes", "automotive_design", 2000) };
        let raw = |this: &mut Self, s: String| this.t.add(Ent::Raw(s));
        let ac = raw(self, format!("APPLICATION_CONTEXT({})", string(ctx_name)));
        raw(self, format!("APPLICATION_PROTOCOL_DEFINITION('international standard',{},{year},#{ac})", string(proto)));
        let pc = raw(self, format!("PRODUCT_CONTEXT('',#{ac},'mechanical')"));
        let pr = raw(self, format!("PRODUCT({name},{name},'',(#{pc}))"));
        raw(self, format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#{pr}))"));
        let pf = raw(self, format!("PRODUCT_DEFINITION_FORMATION('','',#{pr})"));
        let dc = raw(self, format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{ac},'design')"));
        let pd = raw(self, format!("PRODUCT_DEFINITION('design','',#{pf},#{dc})"));
        let pds = raw(self, format!("PRODUCT_DEFINITION_SHAPE('','',#{pd})"));
        // units: millimetre, radian, steradian; the model tolerance as the uncertainty
        let len = raw(self, "(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.))".into());
        let ang = raw(self, "(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.))".into());
        let sol = raw(self, "(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT())".into());
        let mut tol = String::new();
        real(&mut tol, self.t.r(self.b.tol.max(1e-12)));
        let unc = raw(self, format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({tol}),#{len},'distance_accuracy_value','')"));
        let ctx = raw(self, format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{len},#{ang},#{sol})) REPRESENTATION_CONTEXT('',''))"));
        let place = self.axis2([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let mut reps = vec![];
        for (kind, set) in [("ADVANCED_BREP_SHAPE_REPRESENTATION", &items.solids), ("MANIFOLD_SURFACE_SHAPE_REPRESENTATION", &items.surfaces)] {
            // a body without any shell still has its (empty) representation
            if set.is_empty() && !(kind.starts_with("ADV") && items.surfaces.is_empty()) { continue; }
            let it: Vec<u32> = std::iter::once(place).chain(set.iter().copied()).collect();
            reps.push(raw(self, format!("{kind}({name},{},#{ctx})", refs(&it))));
        }
        for r in reps { raw(self, format!("SHAPE_DEFINITION_REPRESENTATION(#{pds},#{r})")); }
    }
}

/// parameter window of a face's surface from its boundary: the surface's own domain when that is small, else the
/// box of the boundary points' parameters (5 % wider)
pub(crate) fn window(b: &Body, f: Id<Face>) -> Option<[f64; 4]> {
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
fn compress(k: &[f64]) -> (Vec<u32>, Vec<f64>) {
    let (mut m, mut v): (Vec<u32>, Vec<f64>) = (vec![], vec![]);
    for &x in k { if v.last() == Some(&x) { *m.last_mut().unwrap() += 1; } else { m.push(1); v.push(x); } }
    (m, v)
}
