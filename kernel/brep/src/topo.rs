//! B-rep topology.
//!
//! Entities live in chunked copy-on-write arenas: cloning a `Body` copies only chunk handles, and an edit copies
//! just the chunks it touches (structural sharing between versions; immutable bodies are safe to share across
//! threads). Ids are typed indices. Every face and edge carries its own tolerance and a provenance record
//! (which operation created it, from which input entity), which persistent naming builds on.
use crate::geom::{Surf, V};
use crate::nurbs::Crv;
use std::marker::PhantomData;
use std::sync::Arc;

const CHUNK: usize = 256;

/// typed index into an arena
pub struct Id<T>(pub u32, PhantomData<fn() -> T>);
impl<T> Id<T> { pub fn new(i: usize) -> Self { Id(i as u32, PhantomData) } pub fn ix(self) -> usize { self.0 as usize } }
impl<T> Clone for Id<T> { fn clone(&self) -> Self { *self } }
impl<T> Copy for Id<T> {}
impl<T> PartialEq for Id<T> { fn eq(&self, o: &Self) -> bool { self.0 == o.0 } }
impl<T> Eq for Id<T> {}
impl<T> std::hash::Hash for Id<T> { fn hash<H: std::hash::Hasher>(&self, h: &mut H) { self.0.hash(h) } }
impl<T> std::fmt::Debug for Id<T> { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "#{}", self.0) } }

/// chunked copy-on-write arena
pub struct Arena<T> { chunks: Vec<Arc<Vec<T>>>, len: usize }
impl<T> Default for Arena<T> { fn default() -> Self { Arena { chunks: vec![], len: 0 } } }
impl<T> Clone for Arena<T> { fn clone(&self) -> Self { Arena { chunks: self.chunks.clone(), len: self.len } } }
impl<T: Clone> Arena<T> {
    pub fn len(&self) -> usize { self.len }
    pub fn is_empty(&self) -> bool { self.len == 0 }
    pub fn push(&mut self, v: T) -> Id<T> {
        if self.len.is_multiple_of(CHUNK) { self.chunks.push(Arc::new(Vec::with_capacity(CHUNK))); }
        Arc::make_mut(self.chunks.last_mut().unwrap()).push(v);
        self.len += 1;
        Id::new(self.len - 1)
    }
    pub fn get(&self, id: Id<T>) -> &T { &self.chunks[id.ix() / CHUNK][id.ix() % CHUNK] }
    /// mutable access; copies the chunk first if another body version shares it
    pub fn get_mut(&mut self, id: Id<T>) -> &mut T { &mut Arc::make_mut(&mut self.chunks[id.ix() / CHUNK])[id.ix() % CHUNK] }
    pub fn ids(&self) -> impl Iterator<Item = Id<T>> { (0..self.len).map(Id::new) }
    pub fn iter(&self) -> impl Iterator<Item = (Id<T>, &T)> { self.ids().map(move |i| (i, self.get(i))) }
    /// number of chunks physically shared with `other` (structural sharing between versions)
    pub fn shared_chunks(&self, other: &Self) -> usize { self.chunks.iter().zip(&other.chunks).filter(|(a, b)| Arc::ptr_eq(a, b)).count() }
}

/// which operation created an entity, and from which input entity (0 = none)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Origin { pub op: u32, pub src: u32 }

#[derive(Clone)] pub struct Vertex { pub p: V, pub tol: f64 }
#[derive(Clone)] pub struct Edge { pub curve: Option<Arc<dyn Crv>>, pub v: [Id<Vertex>; 2], pub t: [f64; 2], pub tol: f64, pub origin: Origin }
/// use of an edge by a loop; `sense` = traversed along the edge direction
#[derive(Clone)] pub struct Coedge { pub edge: Id<Edge>, pub sense: bool }
#[derive(Clone)] pub struct Loop { pub coedges: Vec<Id<Coedge>> }
/// `sense` = face normal agrees with the surface normal
#[derive(Clone)] pub struct Face { pub surface: Arc<dyn Surf>, pub sense: bool, pub loops: Vec<Id<Loop>>, pub tol: f64, pub origin: Origin }
#[derive(Clone)] pub struct Shell { pub faces: Vec<Id<Face>>, pub closed: bool }

/// a body: shells of faces; cheap to clone, edits copy only touched chunks
#[derive(Clone, Default)]
pub struct Body {
    pub vertices: Arena<Vertex>,
    pub edges: Arena<Edge>,
    pub coedges: Arena<Coedge>,
    pub loops: Arena<Loop>,
    pub faces: Arena<Face>,
    pub shells: Arena<Shell>,
    /// model tolerance (model units)
    pub tol: f64,
}
impl Body {
    /// coedges of all loops of a face
    pub fn face_coedges(&self, f: Id<Face>) -> impl Iterator<Item = &Coedge> + '_ {
        self.faces.get(f).loops.iter().flat_map(move |&l| self.loops.get(l).coedges.iter().map(move |&c| self.coedges.get(c)))
    }
    /// each loop of a face as (edge, sense) pairs
    pub fn face_loops(&self, f: Id<Face>) -> Vec<Vec<(Id<Edge>, bool)>> {
        self.faces.get(f).loops.iter().map(|&l| self.loops.get(l).coedges.iter().map(|&c| { let ce = self.coedges.get(c); (ce.edge, ce.sense) }).collect()).collect()
    }
    /// faces of all shells
    pub fn shell_faces(&self) -> impl Iterator<Item = Id<Face>> + '_ { self.shells.iter().flat_map(|(_, s)| s.faces.iter().copied()) }
    /// coedge count per edge over the faces of all shells
    pub fn edge_uses(&self) -> Vec<u32> {
        let mut u = vec![0u32; self.edges.len()];
        for f in self.shell_faces() { for ce in self.face_coedges(f) { u[ce.edge.ix()] += 1; } }
        u
    }
    /// start and end vertex of a coedge in traversal direction
    pub fn coedge_ends(&self, c: Id<Coedge>) -> (Id<Vertex>, Id<Vertex>) {
        let ce = self.coedges.get(c);
        let e = self.edges.get(ce.edge);
        if ce.sense { (e.v[0], e.v[1]) } else { (e.v[1], e.v[0]) }
    }
    /// a body made of the given faces (one closed shell), with only the entities they use
    pub fn extract(&self, faces: &[Id<Face>]) -> Body {
        let mut b = Body { tol: self.tol, ..Default::default() };
        let mut vm = std::collections::HashMap::new();
        let mut em = std::collections::HashMap::new();
        let mut fs = vec![];
        for &f in faces {
            let fc = self.faces.get(f);
            let loops = fc.loops.iter().map(|&l| {
                let coedges = self.loops.get(l).coedges.iter().map(|&c| {
                    let ce = self.coedges.get(c);
                    let edge = *em.entry(ce.edge).or_insert_with(|| {
                        let mut e = self.edges.get(ce.edge).clone();
                        e.v = e.v.map(|v| *vm.entry(v).or_insert_with(|| b.vertices.push(self.vertices.get(v).clone())));
                        b.edges.push(e)
                    });
                    b.coedges.push(Coedge { edge, sense: ce.sense })
                }).collect();
                b.loops.push(Loop { coedges })
            }).collect();
            fs.push(b.faces.push(Face { loops, ..fc.clone() }));
        }
        b.shells.push(Shell { faces: fs, closed: true });
        b
    }
    pub fn stats(&self) -> String {
        format!("{} shells, {} faces, {} loops, {} edges, {} vertices", self.shells.len(), self.faces.len(), self.loops.len(), self.edges.len(), self.vertices.len())
    }
}

/// union-find over 0..n; the smaller root wins (deterministic)
pub struct Dsu(Vec<u32>);
impl Dsu {
    pub fn new(n: usize) -> Self { Dsu((0..n as u32).collect()) }
    pub fn find(&mut self, mut i: u32) -> u32 {
        while self.0[i as usize] != i { self.0[i as usize] = self.0[self.0[i as usize] as usize]; i = self.0[i as usize]; }
        i
    }
    pub fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b { self.0[a.max(b) as usize] = a.min(b); }
    }
}

/// parameter window of a face's surface from its boundary: the surface's own domain when that is small, else the
/// box of the boundary points' parameters (5 % wider)
pub fn window(b: &Body, f: Id<Face>) -> Option<[f64; 4]> {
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clone_shares_chunks_and_edit_copies_only_the_touched_chunk() {
        let mut a: Arena<Vertex> = Arena::default();
        for i in 0..10 * CHUNK { a.push(Vertex { p: [i as f64, 0.0, 0.0], tol: 0.0 }); }
        let mut b = a.clone();
        assert_eq!(b.shared_chunks(&a), 10);
        b.get_mut(Id::new(3 * CHUNK + 5)).p[1] = 1.0;
        assert_eq!(b.shared_chunks(&a), 9);
        assert_eq!(a.get(Id::new(3 * CHUNK + 5)).p[1], 0.0);
        assert_eq!(b.get(Id::new(3 * CHUNK + 5)).p[1], 1.0);
    }
}
