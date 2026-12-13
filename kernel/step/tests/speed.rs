//! Speed budgets of the kernel's main operations, one thread each, load-aware (see `testkit::speed`): the budget of
//! an operation is `base` x `MARGIN`, `base` being its CPU time over the calibration workload's on a quiet machine
//! (read them with `SPEED_BASE=1 cargo test --release -p brep --test speed -- --nocapture --test-threads 1`).
//! Replaces the old ad-hoc timings (primitive builds, blend cases): each operation is also run once outside the
//! timing and checked for correctness, so a fast wrong answer fails.
#[path = "../../brep/tests/common/mod.rs"]
mod common;
use brep::blend::{chamfer, fillet};
use brep::boolean::{boolean, Op};
use brep::make::*;
use brep::tess::{tessellate, Opts};
use brep::topo::*;
use common::*;
use testkit::speed::assert_speed;

fn faces(b: &Body) -> Vec<Id<Face>> { b.shell_faces().collect() }
fn boxes(n: usize) -> String { step_boxes(&(0..n).map(|i| ([3.0 * i as f64, 0.0, 0.0], [1.0; 3])).collect::<Vec<_>>()) }

#[test]
fn step_parse() {
    let text = boxes(300);
    assert!(step::p21::parse(text.as_bytes(), 1).unwrap().ents().len() > 300 * 50);
    assert_speed("step_parse (300 boxes)", BASE_PARSE, || { std::hint::black_box(step::p21::parse(text.as_bytes(), 1).unwrap().ents().len()); });
}

#[test]
fn step_import() {
    let text = boxes(300);
    let imp = || step::from_bytes_in(text.as_bytes(), 1, step::Units::Model).unwrap();
    let r = imp();
    assert_eq!((r.body.shells.len(), r.body.faces.len()), (300, 1800));
    assert_speed("step_import (300 boxes)", BASE_IMPORT, || { std::hint::black_box(imp().body.faces.len()); });
}

#[test]
fn tessellation() {
    let bodies = [sphere(O, 1.0).unwrap(), torus(O, 2.0, 0.5, X, Y, Z).unwrap(), cone(O, 1.0, 0.2, 2.0, X, Y, Z).unwrap(), boolean(&block(O, [1.5; 3]), &cyl(O, 0.7, 2.0), Op::Difference, 1).0];
    let run = |b: &Body| tessellate(b, &faces(b), &Opts { chord: 1e-3, ..Default::default() }, 1);
    for b in &bodies { let (m, st) = run(b); assert_eq!((brep::tess::open_edges(&m), st.empty, st.coarse), ((0, 0), 0, 0)); }
    assert_speed("tessellation (4 bodies, chord 1e-3)", BASE_TESS, || { for b in &bodies { std::hint::black_box(run(b).0.tri.len()); } });
}

#[test]
fn boolean_ops() {
    let (a, c) = (block(O, [1.0; 3]), cyl(O, 0.5, 2.0));
    let (s, t) = (cylinder(O, 1.0, 1.0, X, Y, Z), cylinder(O, 1.0, 1.0, X, [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]));
    let (d, _) = boolean(&a, &c, Op::Difference, 1);
    assert!((exact_va(&d).0 - (8.0 - PI * 0.25 * 2.0)).abs() < 1e-6);
    let (i, _) = boolean(&s, &t, Op::Intersection, 1);
    assert!((exact_va(&i).0 - 16.0 / 3.0).abs() < 1e-6, "Steinmetz solid");
    assert_speed("boolean (box - cylinder, cylinder ^ cylinder)", BASE_BOOLEAN, || {
        std::hint::black_box(boolean(&a, &c, Op::Difference, 1).0.faces.len());
        std::hint::black_box(boolean(&s, &t, Op::Intersection, 1).0.faces.len());
    });
}

#[test]
fn blends() {
    let b = block(O, [10.0; 3]);
    let edges: Vec<_> = b.edges.ids().collect();
    let (f, c) = (fillet(&b, &edges, 2.0).unwrap(), chamfer(&b, &edges, 2.0).unwrap());
    for x in [&f, &c] { assert_eq!(brep::check::check(x, 9, 1).violations(), 0); }
    assert!((brep::mesh::volume(&c, &faces(&c)).0 - 7568.0).abs() < 1e-6, "chamfered box volume");
    let exact = { let (a, r): (f64, f64) = (20.0, 2.0); let c = a - 2.0 * r; c * c * c + 6.0 * r * c * c + 3.0 * PI * r * r * c + 4.0 / 3.0 * PI * r * r * r };
    assert!((brep::mesh::volume(&f, &faces(&f)).0 - exact).abs() < 1e-6 * exact, "filleted box volume");
    assert_speed("blends (fillet and chamfer of a box's 12 edges) x 10", BASE_BLEND, || {
        for _ in 0..10 { std::hint::black_box(fillet(&b, &edges, 2.0).unwrap().faces.len()); std::hint::black_box(chamfer(&b, &edges, 2.0).unwrap().faces.len()); }
    });
}

#[test]
fn fillet_of_hole_edges() {
    let mut p = block([0.0, 0.0, 0.0], [10.0, 10.0, 2.5]);
    for i in 0..3 { for j in 0..3 { p = boolean(&p, &cylinder([-6.0 + 6.0 * i as f64, -6.0 + 6.0 * j as f64, 0.0], 1.5, 5.0, X, Y, Z), Op::Difference, 1).0; } }
    let top: Vec<_> = p.edges.ids().filter(|&e| { let ed = p.edges.get(e); ed.v[0] == ed.v[1] && p.vertices.get(ed.v[0]).p[2] > 0.0 }).collect();
    assert_eq!(top.len(), 9);
    let f = fillet(&p, &top, 0.5).unwrap();
    assert_eq!(brep::check::check(&f, 9, 1).violations(), 0);
    assert_speed("fillet of 9 hole edges x 10", BASE_HOLES, || { for _ in 0..10 { std::hint::black_box(fillet(&p, &top, 0.5).unwrap().faces.len()); } });
}

#[test]
fn primitives() {
    let rect = Profile { o: [0.0; 3], x: X, y: Y, outer: Ring::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]]), holes: vec![Ring::circle([5.0, 2.5], 1.0)] };
    let tube = Profile { o: [0.0; 3], x: X, y: Z, outer: Ring::polygon(&[[3.0, 0.0], [5.0, 0.0], [5.0, 4.0], [3.0, 4.0]]), holes: vec![] };
    let build = || {
        let mut n = block(O, [5.0, 10.0, 15.0]).faces.len() + cylinder(O, 5.0, 10.0, X, Y, Z).faces.len() + sphere(O, 5.0).unwrap().faces.len();
        n += cone(O, 5.0, 2.0, 10.0, X, Y, Z).unwrap().faces.len() + torus(O, 10.0, 2.0, X, Y, Z).unwrap().faces.len();
        n + extrude(&rect, [0.0, 0.0, 3.0]).unwrap().faces.len() + revolve(&tube, O, Z, 2.0 * PI).unwrap().faces.len()
    };
    assert_eq!(build(), 38, "faces of the seven primitives");
    assert_speed("primitives (box, cylinder, sphere, cone, torus, extrusion, revolution) x 100", BASE_PRIM, || { for _ in 0..100 { std::hint::black_box(build()); } });
}

#[test]
fn exact_integrals() {
    let mut r = testkit::rng(81);
    let bodies: Vec<Body> = vec![sphere(O, 1.0).unwrap(), torus(O, 2.0, 0.5, X, Y, Z).unwrap(), cone(O, 1.0, 0.2, 2.0, X, Y, Z).unwrap(), moved(&cylinder(O, 0.8, 1.2, X, Y, Z), &mut r), block(O, [1.0, 2.0, 3.0])];
    let want = [4.0 / 3.0 * PI, 2.0 * PI * PI * 2.0 * 0.25, PI * 2.0 / 3.0 * (1.0 + 0.2 + 0.04), 2.0 * PI * 0.64 * 1.2, 48.0];
    for (b, w) in bodies.iter().zip(want) { assert!((exact_va(b).0 - w).abs() < 1e-11 * w); }
    assert_speed("exact volume and area (5 bodies)", BASE_INTEGRAL, || { for b in &bodies { std::hint::black_box(exact_va(b)); } });
}

#[test]
fn sewing() {
    let solid = cylinder(O, 1.0, 1.0, X, Y, Z);
    let loose = explode(&solid);
    let mut once = loose.clone();
    let st = brep::sew::sew(&mut once, 1e-6);
    assert_eq!((st.free_after, st.shells_after, st.closed_after, st.conflicts), (0, 1, 1, 0));
    assert_speed("sewing (a cylinder's 3 loose faces; a box's 6)", BASE_SEW, || {
        for b in [&loose, &explode(&block(O, [1.0; 3]))] { let mut c = b.clone(); std::hint::black_box(brep::sew::sew(&mut c, 1e-6).shells_after); }
    });
}

/// every face as its own open shell with its own vertices and edges
fn explode(b: &Body) -> Body {
    let mut o = Body { tol: b.tol, ..Default::default() };
    for &f in b.shells.iter().flat_map(|(_, s)| s.faces.iter()) {
        let fc = b.faces.get(f);
        let mut vmap = std::collections::HashMap::new();
        let loops = fc.loops.iter().map(|&l| {
            let cs = b.loops.get(l).coedges.iter().map(|&c| {
                let (ce, ed) = (b.coedges.get(c), b.edges.get(b.coedges.get(c).edge));
                let v = ed.v.map(|v| *vmap.entry(v.0).or_insert_with(|| o.vertices.push(b.vertices.get(v).clone())));
                let e = o.edges.push(Edge { curve: ed.curve.clone(), v, t: ed.t, tol: ed.tol, origin: ed.origin });
                o.coedges.push(Coedge { edge: e, sense: ce.sense })
            }).collect();
            o.loops.push(Loop { coedges: cs })
        }).collect();
        let nf = o.faces.push(Face { surface: fc.surface.clone(), sense: fc.sense, loops, tol: fc.tol, origin: fc.origin });
        o.shells.push(Shell { faces: vec![nf], closed: false });
    }
    o
}

// ratios of CPU time to the calibration workload, measured on a quiet machine (SPEED_BASE=1)
const BASE_PARSE: f64 = 1.9;
const BASE_IMPORT: f64 = 3.4;
const BASE_TESS: f64 = 26.5;
const BASE_BOOLEAN: f64 = 0.47;
const BASE_BLEND: f64 = 0.65;
const BASE_HOLES: f64 = 0.45;
const BASE_PRIM: f64 = 7.2;
const BASE_INTEGRAL: f64 = 2.25;
const BASE_SEW: f64 = 0.68;
