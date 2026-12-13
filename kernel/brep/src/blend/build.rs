//! Edges, end curves and faces of the rebuilt body.
use kcore::dmath::Det;
use super::*;
use std::f64::consts::PI;

impl<'a> Ctx<'a> {
    fn origin(&self, i: usize) -> Origin { Origin { op: if matches!(self.op, Op::Fillet(_)) { OP_FILLET } else { OP_CHAMFER }, src: self.bls[i].e.0 + 1 } }
    fn new_edge(&mut self, i: usize, curve: Arc<dyn Crv>, v: [Id<Vertex>; 2], t: [f64; 2]) -> Id<Edge> {
        let e = self.nb.edges.push(Edge { curve: Some(curve), v, t, tol: self.tol, origin: self.origin(i) });
        self.capc.insert((v[0].0.min(v[1].0), v[0].0.max(v[1].0)), e);
        e
    }
    /// the end curve already made between two vertices (blends that meet along it share it)
    fn shared(&self, a: Id<Vertex>, c: Id<Vertex>) -> Option<Id<Edge>> { self.capc.get(&(a.0.min(c.0), a.0.max(c.0))).copied() }
    /// straight edge between two new vertices
    pub(super) fn segment(&mut self, i: usize, a: Id<Vertex>, c: Id<Vertex>) -> Id<Edge> {
        if let Some(e) = self.shared(a, c) { return e; }
        let (pa, pc) = (self.pos(a), self.pos(c));
        self.new_edge(i, Arc::new(LineC { o: pa, d: sub(pc, pa) }), [a, c], [0.0, 1.0])
    }
    /// the contact vertices of blend end (i, e) on its two faces
    pub(super) fn ends_of(&self, i: usize, e: usize) -> R<[Id<Vertex>; 2]> { let f = self.bls[i].f; Ok([self.cv(i, e, f[0])?, self.cv(i, e, f[1])?]) }
    pub(super) fn seg_cap(&mut self, i: usize, e: usize) -> R<Id<Edge>> { let [a, c] = self.ends_of(i, e)?; Ok(self.segment(i, a, c)) }
    /// end curve of a cylindrical fillet: the cylinder cut by the plane (po, pn)
    pub(super) fn cyl_cap(&mut self, i: usize, e: usize, po: V, pn: V) -> R<Id<Edge>> {
        let Some(t) = self.bls[i].tube else { return unsup("an end curve of a torus fillet against a face") };
        let [c0, c1] = self.ends_of(i, e)?;
        if let Some(x) = self.shared(c0, c1) { return Ok(x); }
        let pn = unit(pn);
        if dot(pn, t.z).abs() < 1e-6 { return unsup("a fillet end plane parallel to the fillet axis"); }
        let cs = CylSec { c: t.c, x: t.x, y: t.y, z: t.z, r: t.r, po, pn };
        for (u, v) in [(0.0, c0), (t.theta, c1)] { if norm(sub(cs.point(u), self.pos(v))) > 1e-7 * self.scale { return unsup("the fillet end curve misses the contact points (the corner needs a setback)"); } }
        Ok(self.new_edge(i, Arc::new(cs), [c0, c1], [0.0, t.theta]))
    }
    /// end curve of a torus fillet at a pass-through vertex: the tube's circle about the ball centre `o`
    pub(super) fn meridian_cap(&mut self, i: usize, e: usize, o: V) -> R<Id<Edge>> {
        let [c0, c1] = self.ends_of(i, e)?;
        if let Some(x) = self.shared(c0, c1) { return Ok(x); }
        let (w0, w1) = (sub(self.pos(c0), o), sub(self.pos(c1), o));
        let x = unit(w0);
        let y = unit(sub(w1, mulv(x, dot(w1, x))));
        let theta = dot(x, unit(w1)).clamp(-1.0, 1.0).dacos();
        Ok(self.new_edge(i, Arc::new(ConicC { c: o, x, y, a: norm(w0), b: norm(w0) }), [c0, c1], [0.0, theta]))
    }

    /// the contact curve of blend i on its face s, between the contact vertices of its two ends
    pub(super) fn contact_edge(&mut self, i: usize, s: usize) -> R<()> {
        let bl = &self.bls[i];
        let f = bl.f[s];
        let (v0, v1) = (self.cv(i, 0, f)?, self.cv(i, 1, f)?);
        let c = bl.contact[s].clone();
        let (a, b) = (c.param_of(self.pos(v0)).unwrap_or(0.0), c.param_of(self.pos(v1)).unwrap_or(0.0));
        let eps = 1e-9 * self.scale;
        let t = match bl.geo {
            Geo::Line { .. } => { if b <= a + eps { return size("the blend consumes its edge"); } [a, b] }
            Geo::Circle { .. } if bl.closed => { if v0 != v1 { return unsup("a closed circle edge with two contact vertices"); } [a, a + 2.0 * PI] }
            Geo::Circle { .. } => { let w = (b - a).rem_euclid(2.0 * PI); if w < eps { return size("the blend consumes its edge"); } [a, a + w] }
        };
        let e = self.nb.edges.push(Edge { curve: Some(c), v: [v0, v1], t, tol: self.tol, origin: self.origin(i) });
        self.contact.insert((bl.e, f), e);
        Ok(())
    }

    /// an unblended edge, cut where blend contact curves reach its ends
    fn plain_edge(&mut self, g: Id<Edge>) -> R<Id<Edge>> {
        if let Some(&x) = self.emap.get(&g) { return Ok(x); }
        let ed = self.b.edges.get(g).clone();
        let (mut v, mut t) = (ed.v, ed.t);
        let cut = (0..2).any(|k| self.vk.contains_key(&Key::G(g, k as u8)));
        if cut && ed.v[0] == ed.v[1] { return unsup("a closed edge cut by a blend"); }
        for k in 0..2 {
            v[k] = match self.vk.get(&Key::G(g, k as u8)) {
                Some(&nv) => { if let Some(c) = &ed.curve { t[k] = t_near(c.as_ref(), self.pos(nv), ed.t[k]); } nv }
                None => { if self.touched.contains(&ed.v[k]) { return unsup("an edge end at a blended vertex that no contact curve reaches"); } self.old_vertex(ed.v[k]) }
            };
        }
        if cut {
            let (dir, sc) = ((ed.t[1] - ed.t[0]).signum(), 1e-9 * (1.0 + (ed.t[1] - ed.t[0]).abs()));
            if !((t[0] - ed.t[0]) * dir >= -sc && (ed.t[1] - t[1]) * dir >= -sc && (t[1] - t[0]) * dir > sc) { return size("a blend consumes an adjacent edge"); }
        }
        let x = self.nb.edges.push(Edge { v, t, ..ed });
        self.emap.insert(g, x);
        Ok(x)
    }

    /// append the edges walking from vertex `cur`, each in the direction that continues the walk
    fn walk(&self, items: &mut Vec<(Id<Edge>, bool)>, edges: impl Iterator<Item = Id<Edge>>, cur: &mut Id<Vertex>) -> R<()> {
        for e in edges {
            let v = self.nb.edges.get(e).v;
            if v[0] == *cur { items.push((e, true)); *cur = v[1]; } else if v[1] == *cur { items.push((e, false)); *cur = v[0]; } else { return unsup("a corner whose end curves do not connect"); }
        }
        Ok(())
    }
    fn push_loops(&mut self, loops: Vec<Vec<(Id<Edge>, bool)>>) -> Vec<Id<Loop>> {
        loops.into_iter().map(|l| { let coedges = l.into_iter().map(|(edge, sense)| self.nb.coedges.push(Coedge { edge, sense })).collect(); self.nb.loops.push(Loop { coedges }) }).collect()
    }

    /// a face of the input with blended edges replaced by contact curves, cut edges, and end curves at corners
    pub(super) fn old_face(&mut self, f: Id<Face>) -> R<Id<Face>> {
        let fc = self.b.faces.get(f).clone();
        let mut loops = vec![];
        for &l in &fc.loops {
            let co: Vec<Coedge> = self.b.loops.get(l).coedges.iter().map(|&c| self.b.coedges.get(c).clone()).collect();
            let mut items: Vec<(Id<Edge>, bool)> = vec![];
            for i in 0..co.len() {
                let a = &co[i];
                let e = if self.idx.contains_key(&a.edge) { self.contact[&(a.edge, f)] } else { self.plain_edge(a.edge)? };
                items.push((e, a.sense));
                let (b, v) = (&co[(i + 1) % co.len()], if a.sense { self.b.edges.get(a.edge).v[1] } else { self.b.edges.get(a.edge).v[0] });
                if let (Some(&cap), false, false) = (self.fcap.get(&v), self.idx.contains_key(&a.edge), self.idx.contains_key(&b.edge)) {
                    let ev = self.nb.edges.get(e).v;
                    let mut cur = if a.sense { ev[1] } else { ev[0] };
                    self.walk(&mut items, std::iter::once(cap), &mut cur)?;
                }
            }
            loops.push(items);
        }
        let loops = self.push_loops(loops);
        Ok(self.nb.faces.push(Face { loops, ..fc }))
    }

    /// the blend face of edge i: contact curve on f[0] backwards, end curves, contact curve on f[1] forwards
    pub(super) fn blend_face(&mut self, i: usize, used: &mut HashMap<Id<Edge>, bool>) -> R<Id<Face>> {
        let bl = &self.bls[i];
        let (e, f) = (bl.e, bl.f);
        let (surface, sense) = bl.surface(self.b, self.scale)?;
        let mut items = vec![(self.contact[&(e, f[0])], false)];
        let mut cur = self.cv(i, 0, f[0])?;
        self.walk(&mut items, self.cap[&(i, 0)].iter().copied(), &mut cur)?;
        items.push((self.contact[&(e, f[1])], true));
        cur = self.cv(i, 1, f[1])?;
        self.walk(&mut items, self.cap[&(i, 1)].iter().rev().copied(), &mut cur)?;
        if cur != self.cv(i, 1, f[0])? { return unsup("a blend face whose loop does not close"); }
        let contacts: HashSet<Id<Edge>> = [self.contact[&(e, f[0])], self.contact[&(e, f[1])]].into();
        for &(c, s) in &items { if !contacts.contains(&c) { used.insert(c, s); } }
        let loops = self.push_loops(vec![items]);
        Ok(self.nb.faces.push(Face { surface, sense, loops, tol: self.tol, origin: self.origin(i) }))
    }

    /// sphere patch of three fillets meeting at a vertex
    pub(super) fn patch_face(&mut self, o: V, ends: &[(usize, usize)], used: &HashMap<Id<Edge>, bool>) -> R<Id<Face>> {
        let i0 = ends.iter().map(|e| e.0).min_by_key(|&i| self.bls[i].e.0).unwrap();
        let (r, sg) = (self.op.size(), self.bls[ends[0].0].sg);
        let caps: Vec<Id<Edge>> = ends.iter().map(|e| self.cap[e][0]).collect();
        let mut vs: Vec<Id<Vertex>> = caps.iter().flat_map(|&c| self.nb.edges.get(c).v).collect();
        vs.sort_by_key(|v| v.0);
        vs.dedup();
        if vs.len() != 3 { return unsup("a vertex blend that is not a triangle"); }
        let dirs: Vec<V> = vs.iter().map(|&q| unit(sub(self.pos(q), o))).collect();
        let dc = unit(dirs.iter().fold([0.0; 3], |s, &d| addv(s, d)));
        if dirs.iter().any(|&d| dot(d, dc) < 0.26) { return unsup("a vertex blend wider than 75 degrees about its centre"); }
        let z = unit(cross(dc, if dc[0].abs() < 0.6 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
        let x = mulv(dc, -1.0);
        let s: Arc<dyn Surf> = Arc::new(Moved { s: Box::new(Sphere { r }), r: frame(x, cross(z, x), z), t: o });
        let sense = edge::agrees(s.as_ref(), addv(o, mulv(dc, r)), mulv(dc, sg));
        let mut left: Vec<(Id<Edge>, bool)> = caps.iter().map(|c| (*c, !used.get(c).copied().unwrap_or(false))).collect();
        let mut items = vec![left.remove(0)];
        while !left.is_empty() {
            let (e, s) = *items.last().unwrap();
            let end = { let v = self.nb.edges.get(e).v; if s { v[1] } else { v[0] } };
            let Some(k) = left.iter().position(|&(e, s)| { let v = self.nb.edges.get(e).v; (if s { v[0] } else { v[1] }) == end }) else { return unsup("a vertex blend whose end curves do not close") };
            items.push(left.remove(k));
        }
        let loops = self.push_loops(vec![items]);
        Ok(self.nb.faces.push(Face { surface: s, sense, loops, tol: self.tol, origin: self.origin(i0) }))
    }

    /// Faces with several loops (holes) must not have their loops cross: a blend's contact curve on such a face can
    /// run into another loop without any edge of its own being consumed (neighbouring holes, the outer boundary).
    /// Faces with one loop are covered by the per-edge tests (a contact curve that leaves its face consumes an
    /// adjacent edge). Polylines of chordal tolerance 4e-3 of the size resolve overlaps deeper than about twice that.
    /// Only faces where edges of two different loops come within each other's bounding boxes are examined.
    pub(super) fn validate(&self, faces: &[Id<Face>]) -> R<()> {
        let sag = 4e-3 * self.op.size();
        for &f in faces {
            let fc = self.nb.faces.get(f);
            if fc.loops.len() < 2 || !self.loops_near(f) { continue; }
            if !crate::trim::Trim::with_sag(&self.nb, fc.surface.as_ref(), fc.sense, &self.nb.face_loops(f), sag).crossing_edges().is_empty() { return size("the blend makes the loops of a face cross"); }
        }
        Ok(())
    }

    /// do edges of two different loops of the face have overlapping boxes (nine samples of each edge, widened by twice
    /// the largest sagitta of the inscribed polyline)
    fn loops_near(&self, f: Id<Face>) -> bool {
        let mut boxes: Vec<(usize, [V; 2])> = vec![];
        for (li, l) in self.nb.face_loops(f).iter().enumerate() {
            for &(e, _) in l {
                let ed = self.nb.edges.get(e);
                let Some(c) = &ed.curve else { return true };
                let at = |k: usize| c.point(ed.t[0] + (ed.t[1] - ed.t[0]) * k as f64 / 16.0);
                let pts: Vec<V> = (0..=16).step_by(2).map(at).collect();
                let (mut lo, mut hi) = (pts[0], pts[0]);
                for p in &pts { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
                // twice the largest gap between a chord's midpoint and the curve
                let w = 2.0 * (0..8).map(|k| norm(sub(at(2 * k + 1), mulv(addv(pts[k], pts[k + 1]), 0.5)))).fold(0.0, f64::max);
                boxes.push((li, [sub(lo, [w; 3]), addv(hi, [w; 3])]));
            }
        }
        (0..boxes.len()).any(|i| (i + 1..boxes.len()).any(|j| boxes[i].0 != boxes[j].0 && (0..3).all(|k| boxes[i].1[0][k] <= boxes[j].1[1][k] && boxes[j].1[0][k] <= boxes[i].1[1][k])))
    }
}
