//! Every violation kind of `check::check` is detected on a body damaged in exactly that way, and a sound body reports
//! none (so a count in one kind cannot hide behind another).
mod common;
use brep::check::{check, Report};
use brep::geom::*;
use brep::make::*;
use brep::nurbs::LineC;
use brep::topo::*;
use common::*;
use std::sync::Arc;

fn sound() -> Body { block([0.0; 3], [1.0, 2.0, 3.0]) }
fn rep(b: &Body) -> Report { check(b, 7, 1) }

#[test]
fn sound_bodies_report_nothing() {
    for b in [sound(), cylinder(O, 1.0, 1.0, X, Y, Z), sphere(O, 1.0).unwrap(), torus(O, 3.0, 1.0, X, Y, Z).unwrap(), cone(O, 1.0, 0.5, 2.0, X, Y, Z).unwrap()] {
        let r = rep(&b);
        assert_eq!((r.violations(), r.nonmanifold, r.edges_without_curve), (0, 0, 0), "{r:?}");
        assert!(r.max_vertex_dev < 1e-9 && r.max_edge_dev < 1e-9);
    }
}

#[test]
fn open_loop() {
    let mut b = sound();
    // a loop whose coedges no longer chain: swap two coedges of one loop
    let l = b.loops.ids().next().unwrap();
    b.loops.get_mut(l).coedges.swap(0, 2);
    let r = rep(&b);
    assert!(r.loops_open > 0, "{r:?}");
}

#[test]
fn edge_used_once_when_a_face_is_missing() {
    let mut b = sound();
    let s = b.shells.ids().next().unwrap();
    b.shells.get_mut(s).faces.pop();
    let r = rep(&b);
    assert_eq!(r.edge_use, 4, "the 4 edges of the removed face: {r:?}");
    // an open shell is not judged
    b.shells.get_mut(s).closed = false;
    assert_eq!(rep(&b).edge_use, 0);
}

#[test]
fn inconsistent_orientation_when_a_coedge_sense_flips() {
    let mut b = sound();
    let c = b.coedges.ids().next().unwrap();
    let s = b.coedges.get(c).sense;
    b.coedges.get_mut(c).sense = !s;
    let r = rep(&b);
    assert_eq!(r.orientation, 1, "{r:?}");
}

#[test]
fn nonmanifold_edges_are_counted_apart_and_are_valid() {
    // every face twice: each edge used 4 times, twice in each direction
    let mut b = sound();
    let s = b.shells.ids().next().unwrap();
    let fs = b.shells.get(s).faces.clone();
    b.shells.get_mut(s).faces.extend(fs);
    let r = rep(&b);
    assert_eq!((r.nonmanifold, r.violations()), (12, 0), "{r:?}");
}

#[test]
fn vertex_off_its_curve() {
    let mut b = sound();
    let v = b.vertices.ids().next().unwrap();
    b.vertices.get_mut(v).p[0] += 1e-3;
    let r = rep(&b);
    assert!(r.vertex_off_curve >= 3, "a block vertex is the end of 3 edges: {r:?}");
    assert!((r.max_vertex_dev - 1e-3).abs() < 1e-6);
    // within the vertex tolerance it is accepted
    b.vertices.get_mut(v).tol = 2e-3;
    assert_eq!(rep(&b).vertex_off_curve, 0);
}

#[test]
fn edge_off_its_surface() {
    let mut b = sound();
    let f = b.faces.ids().next().unwrap();
    // the face's plane moved by 0.01 along its normal: its edges leave it
    let pl = b.faces.get(f).surface.clone();
    b.faces.get_mut(f).surface = Arc::new(Moved { s: Box::new(pl), r: [X, Y, Z], t: [0.0, 0.0, 0.0] });
    assert_eq!(rep(&b).violations(), 0, "an identity placement changes nothing");
    let d = b.faces.get(f).surface.ev(0.0, 0.0);
    let n = unit(cross(d.u, d.v));
    let pl = b.faces.get(f).surface.clone();
    b.faces.get_mut(f).surface = Arc::new(Moved { s: Box::new(pl), r: [X, Y, Z], t: mulv(n, 0.01) });
    let r = rep(&b);
    assert!(r.edge_off_surface >= 4 && (r.max_edge_dev - 0.01).abs() < 1e-6, "{r:?}");
    // an edge tolerance that covers it makes it acceptable
    for e in b.edges.ids().collect::<Vec<_>>() { b.edges.get_mut(e).tol = 0.02; }
    assert_eq!(rep(&b).edge_off_surface, 0);
}

#[test]
fn edge_without_a_curve_is_counted_not_a_violation() {
    let mut b = sound();
    let e = b.edges.ids().next().unwrap();
    b.edges.get_mut(e).curve = None;
    let r = rep(&b);
    assert_eq!((r.edges_without_curve, r.violations()), (1, 0), "{r:?}");
}

#[test]
fn a_curve_that_misses_both_vertices_is_two_vertex_violations() {
    let mut b = sound();
    let e = b.edges.ids().next().unwrap();
    let ed = b.edges.get(e).clone();
    let (p, q) = (b.vertices.get(ed.v[0]).p, b.vertices.get(ed.v[1]).p);
    // a parallel line, 0.5 away from the true one, over the same parameter range
    let d = sub(q, p);
    let off = if d[0].abs() < 1e-9 { [0.5, 0.0, 0.0] } else { [0.0, 0.5, 0.0] };
    b.edges.get_mut(e).curve = Some(Arc::new(LineC { o: addv(p, off), d: sub(q, p) }));
    b.edges.get_mut(e).t = [0.0, 1.0];
    let r = rep(&b);
    assert!(r.vertex_off_curve >= 2 && r.edge_off_surface >= 1, "{r:?}");
}

#[test]
fn worker_count_does_not_change_the_report() {
    let mut b = sound();
    let v = b.vertices.ids().next().unwrap();
    b.vertices.get_mut(v).p[1] -= 0.01;
    let (a, c) = (check(&b, 9, 1), check(&b, 9, 4));
    assert_eq!((a.vertex_off_curve, a.edge_off_surface, a.edges_without_curve), (c.vertex_off_curve, c.edge_off_surface, c.edges_without_curve));
    assert_eq!((a.max_vertex_dev, a.max_edge_dev), (c.max_vertex_dev, c.max_edge_dev));
}
