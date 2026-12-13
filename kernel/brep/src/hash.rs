//! 64-bit FNV hash of a Body: vertex coordinate bits, edge parameters and ends, curve and surface samples,
//! loop/coedge/face/shell structure and origins. Native and WASM imports of one file must agree.
use crate::topo::*;

struct H(u64);
impl H {
    fn u(&mut self, x: u64) { for b in x.to_le_bytes() { self.0 = (self.0 ^ b as u64).wrapping_mul(0x100000001b3); } }
    fn f(&mut self, x: f64) { self.u(x.to_bits()); }
}

pub fn body_hash(b: &Body, diag: f64, unsupported: &std::collections::HashMap<String, usize>) -> u64 {
    let mut h = H(0xcbf29ce484222325);
    h.f(b.tol); h.f(diag);
    for (_, v) in b.vertices.iter() { v.p.iter().for_each(|&x| h.f(x)); h.f(v.tol); }
    for (_, e) in b.edges.iter() {
        h.u(e.v[0].0 as u64); h.u(e.v[1].0 as u64); e.t.iter().for_each(|&x| h.f(x)); h.f(e.tol); h.u(e.origin.op as u64); h.u(e.origin.src as u64);
        match &e.curve {
            None => h.u(0),
            Some(c) => { h.u(1); let (a, z) = c.range(); h.f(a); h.f(z); for k in 0..=6 { let (p, d, _) = c.ev(a + (z - a) * k as f64 / 6.0); p.iter().chain(&d).for_each(|&x| h.f(x)); } h.u(c.periodic() as u64); }
        }
    }
    for (_, c) in b.coedges.iter() { h.u(c.edge.0 as u64); h.u(c.sense as u64); }
    for (_, l) in b.loops.iter() { h.u(l.coedges.len() as u64); l.coedges.iter().for_each(|c| h.u(c.0 as u64)); }
    for (_, f) in b.faces.iter() {
        h.u(f.sense as u64); h.f(f.tol); h.u(f.origin.op as u64); h.u(f.origin.src as u64);
        h.u(f.loops.len() as u64); f.loops.iter().for_each(|l| h.u(l.0 as u64));
        let d = f.surface.dom(); d.iter().for_each(|&x| h.f(x));
        for i in 0..=4 { for j in 0..=4 { let s = f.surface.ev(d[0] + (d[1] - d[0]) * i as f64 / 4.0, d[2] + (d[3] - d[2]) * j as f64 / 4.0); s.p.iter().chain(&s.u).chain(&s.v).for_each(|&x| h.f(x)); } }
    }
    for (_, s) in b.shells.iter() { h.u(s.closed as u64); h.u(s.faces.len() as u64); s.faces.iter().for_each(|f| h.u(f.0 as u64)); }
    let mut u: Vec<_> = unsupported.iter().collect();
    u.sort();
    for (k, n) in u { k.bytes().for_each(|c| h.u(c as u64)); h.u(*n as u64); }
    h.0
}

