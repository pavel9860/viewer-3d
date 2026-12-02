//! Vertex and edge identification in the working body: appending bodies, welding vertices, one edge per curve, split loops.
use super::*;
use super::events::on_edge;

/// append `o` to `w`, returning the face id offset
pub(super) fn append(w: &mut Body, o: &Body) -> u32 {
    let (nv, ne, nc, nl, nf) = (w.vertices.len() as u32, w.edges.len() as u32, w.coedges.len() as u32, w.loops.len() as u32, w.faces.len() as u32);
    for (_, v) in o.vertices.iter() { w.vertices.push(v.clone()); }
    for (_, e) in o.edges.iter() { let mut e = e.clone(); e.v = e.v.map(|v| Id::new((v.0 + nv) as usize)); w.edges.push(e); }
    for (_, c) in o.coedges.iter() { w.coedges.push(Coedge { edge: Id::new((c.edge.0 + ne) as usize), sense: c.sense }); }
    for (_, l) in o.loops.iter() { w.loops.push(Loop { coedges: l.coedges.iter().map(|c| Id::new((c.0 + nc) as usize)).collect() }); }
    for (_, f) in o.faces.iter() { let mut f = f.clone(); f.loops = f.loops.iter().map(|l| Id::new((l.0 + nl) as usize)).collect(); w.faces.push(f); }
    nf
}

/// vertices welded within a distance (uniform grid)
pub(super) struct Weld { pub(super) tol: f64, pub(super) grid: HashMap<[i64; 3], Vec<Id<Vertex>>> }
impl Weld {
    pub(super) fn key(&self, p: V) -> [i64; 3] { p.map(|x| (x / (4.0 * self.tol)).floor() as i64) }
    pub(super) fn add(&mut self, id: Id<Vertex>, p: V) { let k = self.key(p); self.grid.entry(k).or_default().push(id); }
    pub(super) fn get(&mut self, w: &mut Body, p: V) -> Id<Vertex> {
        let k = self.key(p);
        let mut best: Option<(f64, Id<Vertex>)> = None;
        for dx in -1..=1 { for dy in -1..=1 { for dz in -1..=1 {
            for &v in self.grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]).into_iter().flatten() {
                let d = norm(sub(w.vertices.get(v).p, p));
                if d <= self.tol && best.map_or(true, |b| d < b.0) { best = Some((d, v)); }
            }
        } } }
        if let Some((d, v)) = best { let vt = &mut w.vertices.get_mut(v).tol; *vt = vt.max(d); return v; }
        let v = w.vertices.push(Vertex { p, tol: w.tol });
        self.add(v, p);
        v
    }
}

/// where an edge went: its pieces when split, and the edge it is one with (and whether it runs the same way)
pub(super) type Alias = HashMap<Id<Edge>, (Id<Edge>, bool)>;

pub(super) fn loops_of(w: &Body, f: Id<Face>, split: &HashMap<Id<Edge>, Vec<Id<Edge>>>, alias: &Alias) -> Vec<Vec<(Id<Edge>, bool)>> {
    w.faces.get(f).loops.iter().map(|&l| w.loops.get(l).coedges.iter().flat_map(|&c| {
        let ce = w.coedges.get(c);
        let subs = split.get(&ce.edge).cloned().unwrap_or_else(|| vec![ce.edge]);
        let v: Vec<(Id<Edge>, bool)> = if ce.sense { subs.into_iter().map(|e| (e, true)).collect() } else { subs.into_iter().rev().map(|e| (e, false)).collect() };
        v.into_iter().map(|(e, sense)| alias.get(&e).map_or((e, sense), |&(c, same)| (c, sense == same)))
    }).collect()).collect()
}

/// vertices of different bodies within `tol` are one vertex (the lowest id), so that bodies meeting in a point, along
/// an edge or over a face share the vertices there; `starts[k]` = first vertex of body k. Edges are rewired.
pub(super) fn merge_vertices(w: &mut Body, starts: &[u32], tol: f64) {
    let n = w.vertices.len();
    let body_of = |v: usize| starts.partition_point(|&s| s as usize <= v) - 1;
    // only vertices inside the box of another body's vertices can meet one of its vertices
    let boxes: Vec<[f64; 6]> = (0..starts.len()).map(|k| {
        let r = starts[k] as usize..starts.get(k + 1).map_or(n, |&s| s as usize);
        r.fold([f64::MAX, f64::MIN, f64::MAX, f64::MIN, f64::MAX, f64::MIN], |b, v| { let p = w.vertices.get(Id::new(v)).p; [0, 1, 2].map(|a| [b[2 * a].min(p[a] - tol), b[2 * a + 1].max(p[a] + tol)]).concat().try_into().unwrap() })
    }).collect();
    let near_other = |v: usize, p: V| (0..boxes.len()).any(|k| k != body_of(v) && (0..3).all(|a| p[a] >= boxes[k][2 * a] && p[a] <= boxes[k][2 * a + 1]));
    let mut grid = Weld { tol, grid: HashMap::new() };
    let mut rep: Vec<Id<Vertex>> = w.vertices.ids().collect();
    for v in w.vertices.ids().collect::<Vec<_>>() {
        let p = w.vertices.get(v).p;
        if !near_other(v.ix(), p) { continue; }
        let k = grid.key(p);
        let mut best: Option<(f64, Id<Vertex>)> = None;
        for dx in -1..=1 { for dy in -1..=1 { for dz in -1..=1 {
            for &u in grid.grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]).into_iter().flatten() {
                let d = norm(sub(w.vertices.get(u).p, p));
                if body_of(u.ix()) != body_of(v.ix()) && d <= tol && best.map_or(true, |b| d < b.0) { best = Some((d, u)); }
            }
        } } }
        match best { Some((d, u)) => { rep[v.ix()] = u; let t = &mut w.vertices.get_mut(u).tol; *t = t.max(d); } None => grid.add(v, p) }
    }
    if rep.iter().enumerate().all(|(i, r)| r.ix() == i) { return; }
    for e in w.edges.ids().collect::<Vec<_>>() { let v = w.edges.get(e).v.map(|v| rep[v.ix()]); w.edges.get_mut(e).v = v; }
}

/// edges with the same end vertices along the same curve are one edge: for each of the later ones, the earliest it
/// equals and whether both run the same way. `by_ends` (live edges by their end vertices) keeps only the earliest.
pub(super) fn alias_edges(w: &mut Body, by_ends: &mut HashMap<(u32, u32), Vec<Id<Edge>>>, tol: f64) -> Alias {
    let mid = |e: &Edge| e.curve.as_deref().map(|c| c.point(0.5 * (e.t[0] + e.t[1])));
    // the point `q` on the curve of `e`: its parameter
    let at = |e: &Edge, q: V| e.curve.as_deref().and_then(|c| { let t = t_of(c, q); (on_edge(e, c, t).is_some() && norm(sub(c.point(t), q)) <= tol).then_some(t) });
    let dir = |e: &Edge, t: f64| mulv(e.curve.as_ref().unwrap().ev(t).1, (e.t[1] - e.t[0]).signum());
    let mut alias = Alias::new();
    let mut keys: Vec<(u32, u32)> = by_ends.iter().filter(|(_, v)| v.len() > 1).map(|(k, _)| *k).collect();
    keys.sort_unstable();
    for k in keys {
        let mut kept: Vec<Id<Edge>> = vec![];
        for g in by_ends.remove(&k).unwrap() {
            let found = kept.iter().find_map(|&e| {
                let (ee, eg) = (w.edges.get(e), w.edges.get(g));
                let (me, mg) = (mid(ee)?, mid(eg)?);
                let (te, tg) = (at(ee, mg)?, at(eg, me)?);
                Some((e, dot(dir(ee, te), dir(eg, tg)) > 0.0))
            });
            match found {
                Some((e, same)) => { alias.insert(g, (e, same)); let t = w.edges.get(g).tol; let te = &mut w.edges.get_mut(e).tol; *te = te.max(t); }
                None => kept.push(g),
            }
        }
        by_ends.insert(k, kept);
    }
    alias
}
