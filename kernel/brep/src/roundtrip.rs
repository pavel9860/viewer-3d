//! Comparison of a body with the same body read back from a written file: topology, geometry, enclosed volume and
//! area, validator violations. Faces and edges correspond by their order of first use through the shells (the order
//! a writer emits them in).
use crate::geom::*;
use crate::nurbs::t_of;
use crate::topo::*;
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Cmp {
    /// (shells, faces, loops, coedges, edges, vertices) of the two bodies
    pub counts: [(usize, usize, usize, usize, usize, usize); 2],
    /// face, loop, coedge, edge pairs that differ in sense or edge, and edges where only one side has a curve
    pub topology: usize,
    /// largest distance: vertices, edge curves (samples of one against the other curve), faces (samples of one
    /// surface against the other)
    pub vertex_dev: f64,
    pub edge_dev: f64,
    pub face_dev: f64,
    /// enclosed volume of the closed shells and area of all faces
    pub volume: [f64; 2],
    pub area: [f64; 2],
    pub violations: [usize; 2],
}
impl Cmp {
    pub fn counts_equal(&self) -> bool { self.counts[0] == self.counts[1] }
    pub fn volume_err(&self) -> f64 { (self.volume[0] - self.volume[1]).abs() / self.volume[0].abs().max(1e-300) }
    pub fn area_err(&self) -> f64 { (self.area[0] - self.area[1]).abs() / self.area[0].abs().max(1e-300) }
}

fn counts(b: &Body) -> (usize, usize, usize, usize, usize, usize) { (b.shells.len(), b.faces.len(), b.loops.len(), b.coedges.len(), b.edges.len(), b.vertices.len()) }

/// edges in order of first use through the shells' faces
fn edge_order(b: &Body) -> Vec<Id<Edge>> {
    let mut seen = vec![false; b.edges.len()];
    let mut out = vec![];
    for f in b.shell_faces() { for ce in b.face_coedges(f) { if !std::mem::replace(&mut seen[ce.edge.ix()], true) { out.push(ce.edge); } } }
    out
}

pub fn compare(a: &Body, b: &Body, workers: usize) -> Cmp {
    let mut c = Cmp { counts: [counts(a), counts(b)], ..Default::default() };
    let (ea, eb) = (edge_order(a), edge_order(b));
    let ix = |o: &[Id<Edge>]| o.iter().enumerate().map(|(i, e)| (*e, i)).collect::<HashMap<_, _>>();
    let (ia, ib) = (ix(&ea), ix(&eb));
    c.topology += ea.len().abs_diff(eb.len());
    for (&x, &y) in ea.iter().zip(&eb) {
        let (x, y) = (a.edges.get(x), b.edges.get(y));
        for k in 0..2 { c.vertex_dev = c.vertex_dev.max(norm(sub(a.vertices.get(x.v[k]).p, b.vertices.get(y.v[k]).p))); }
        match (&x.curve, &y.curve) {
            (Some(p), Some(q)) => for k in 0..=10 {
                let pt = p.point(x.t[0] + (x.t[1] - x.t[0]) * k as f64 / 10.0);
                c.edge_dev = c.edge_dev.max(norm(sub(q.point(t_of(q.as_ref(), pt)), pt)));
            },
            (None, None) => {}
            _ => c.topology += 1,
        }
    }
    let (fa, fb): (Vec<_>, Vec<_>) = (a.shell_faces().collect(), b.shell_faces().collect());
    c.topology += fa.len().abs_diff(fb.len());
    for (&f, &g) in fa.iter().zip(&fb) {
        let (x, y) = (a.faces.get(f), b.faces.get(g));
        let (la, lb) = (a.face_loops(f), b.face_loops(g));
        let same = x.sense == y.sense && la.len() == lb.len() && la.iter().zip(&lb).all(|(p, q)| p.len() == q.len() && p.iter().zip(q).all(|(u, v)| u.1 == v.1 && ia.get(&u.0).is_some_and(|i| ib.get(&v.0) == Some(i))));
        if !same { c.topology += 1; }
        // samples inside the middle of the first surface's window
        let d = x.surface.dom();
        for i in 0..5 { for j in 0..5 {
            let (u, v) = (d[0] + (d[1] - d[0]) * (0.2 + 0.15 * i as f64), d[2] + (d[3] - d[2]) * (0.2 + 0.15 * j as f64));
            c.face_dev = c.face_dev.max(dist(y.surface.as_ref(), x.surface.point(u, v)));
        } }
    }
    for (k, body) in [a, b].into_iter().enumerate() {
        c.volume[k] = body.shells.iter().filter(|(_, s)| s.closed).map(|(_, s)| crate::mesh::volume(body, &s.faces).0).sum();
        c.area[k] = crate::mesh::area_of(body, &body.shell_faces().collect::<Vec<_>>()).0;
        c.violations[k] = crate::check::check(body, 5, workers).violations();
    }
    c
}
