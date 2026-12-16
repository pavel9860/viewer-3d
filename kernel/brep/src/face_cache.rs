//! Derived per-face data (UV trim, 3D box) reused across operations.
//!
//! A face's trim depends only on its surface, its sense and the geometry of its loops (curves, parameter ranges,
//! senses, vertex positions). Successive operations (a feature history, a fold of booleans) copy most faces
//! unchanged into new bodies with new ids; the cache recognises them by that content and hands back the stored trim
//! relabelled with the new ids, so results are identical to computing it again. Keys hold the shared surface and
//! curve handles, so an address in a key can never be reused by other geometry while the entry lives. Entries not
//! unused for `KEEP` operations are dropped when the next one begins, which bounds the cache. Eviction only costs a
//! recomputation, never a different result, so operations running at the same time may share one cache.
//! Loops are cached on their own as well: a face that gained a loop (a new hole) reuses the samples of the others.
use crate::nurbs::Crv;
use crate::topo::*;
use crate::trim::{Item, Trim};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// operations an unused entry survives
const KEEP: u64 = 8;

struct LoopEntry { items: Vec<Item>, sag: f64, used: u64, _keep: (Arc<dyn crate::geom::Surf>, Vec<Arc<dyn Crv>>) }
struct Entry { trim: Trim, bbox: [f64; 6], used: u64, _keep: (Arc<dyn crate::geom::Surf>, Vec<Arc<dyn Crv>>) }
/// `FaceCache::default()` keeps entries; `FaceCache::none()` computes everything and stores nothing (one-off operations)
#[derive(Default)]
pub struct FaceCache { m: Mutex<(HashMap<Vec<u64>, Entry>, u64)>, loops: Mutex<HashMap<Vec<u64>, LoopEntry>>, off: bool }

/// content key of a face: surface handle, sense, and per coedge its curve handle, sense, range and end positions
fn key(b: &Body, f: Id<Face>, loops: &[Vec<(Id<Edge>, bool)>]) -> (Vec<u64>, Vec<Arc<dyn Crv>>) {
    let fc = b.faces.get(f);
    let mut k = vec![Arc::as_ptr(&fc.surface) as *const () as u64, fc.sense as u64];
    let mut keep = vec![];
    for l in loops { loop_words(b, l, &mut k, &mut keep); }
    (k, keep)
}
fn loop_words(b: &Body, l: &[(Id<Edge>, bool)], k: &mut Vec<u64>, keep: &mut Vec<Arc<dyn Crv>>) {
    k.push(l.len() as u64);
    for &(e, sense) in l {
        let ed = b.edges.get(e);
        k.push(ed.curve.as_ref().map_or(0, |c| { keep.push(c.clone()); Arc::as_ptr(c) as *const () as u64 }));
        k.extend([sense as u64, ed.t[0].to_bits(), ed.t[1].to_bits()]);
        for v in ed.v { k.extend(b.vertices.get(v).p.map(f64::to_bits)); }
    }
}

impl FaceCache {
    pub fn none() -> FaceCache { FaceCache { off: true, ..Default::default() } }
    /// `Trim::topo` of face `f` with loops `loops`, assembled from cached loops where they are known
    pub fn trim(&self, b: &Body, f: Id<Face>, loops: &[Vec<(Id<Edge>, bool)>]) -> Trim {
        let fc = b.faces.get(f);
        let (s, sense) = (fc.surface.as_ref(), fc.sense);
        if self.off { return Trim::topo(b, s, sense, loops); }
        let tick = self.m.lock().unwrap().1;
        let items = loops.iter().map(|l| {
            let mut k = vec![Arc::as_ptr(&fc.surface) as *const () as u64, sense as u64];
            let mut keep = vec![];
            loop_words(b, l, &mut k, &mut keep);
            if let Some(e) = self.loops.lock().unwrap().get_mut(&k) {
                e.used = tick;
                let mut items = e.items.clone();
                for (it, &(ed, se)) in items.iter_mut().zip(l) { let v = b.edges.get(ed).v; it.e = ed; it.v = if se { v } else { [v[1], v[0]] }; }
                return (items, e.sag);
            }
            let (items, sag) = Trim::loop_items(b, s, sense, l, &Trim::topo_sag_of(b));
            self.loops.lock().unwrap().insert(k, LoopEntry { items: items.clone(), sag, used: tick, _keep: (fc.surface.clone(), keep) });
            (items, sag)
        }).collect();
        Trim::assemble(s, sense, items)
    }
    /// the trim and box of face `f` (with loops `loops`), computed by `make` unless an equal face is cached
    pub fn get(&self, b: &Body, f: Id<Face>, loops: &[Vec<(Id<Edge>, bool)>], make: impl FnOnce() -> (Trim, [f64; 6])) -> (Trim, [f64; 6]) {
        if self.off { return make(); }
        let (k, keep) = key(b, f, loops);
        {
            let mut g = self.m.lock().unwrap();
            let tick = g.1;
            if let Some(e) = g.0.get_mut(&k) { e.used = tick; return (e.trim.clone().relabel(b, loops), e.bbox); }
        }
        let (trim, bbox) = make();
        let mut g = self.m.lock().unwrap();
        let used = g.1;
        g.0.insert(k, Entry { trim: trim.clone(), bbox, used, _keep: (b.faces.get(f).surface.clone(), keep) });
        (trim, bbox)
    }
    /// start an operation: drop entries unused for `KEEP` operations
    pub fn begin(&self) {
        let mut g = self.m.lock().unwrap();
        g.1 += 1;
        let tick = g.1;
        g.0.retain(|_, e| tick - e.used <= KEEP);
        self.loops.lock().unwrap().retain(|_, e| tick - e.used <= KEEP);
    }
    pub fn len(&self) -> usize { self.m.lock().unwrap().0.len() }
    pub fn is_empty(&self) -> bool { self.len() == 0 }
}
