//! Bench cases fillet_box, chamfer_box, fillet_plate_holes (CASES.md): build time of the blends (minimum of 5, one
//! thread), validity, watertightness, and volume against the closed form and OCCT's measured one.
//! cargo test --release -j2 -p brep --test blend_speed -- --ignored --nocapture
mod blend_util;
use blend_util::*;
use brep::blend::*;
use brep::boolean::*;
use brep::make::*;
use brep::topo::*;

fn min_of_5<T>(mut f: impl FnMut() -> T) -> (f64, T) {
    let mut best = f64::MAX;
    let mut out = None;
    for _ in 0..5 { let t = std::time::Instant::now(); let r = f(); best = best.min(t.elapsed().as_secs_f64() * 1e3); out = Some(r); }
    (best, out.unwrap())
}
/// the bench's bool_plate_8: plate 100 x 100 x 5 minus 64 cylinders r 2 at the cell centres
fn plate_8() -> Body {
    let mut b = block([0.0; 3], [50.0, 50.0, 2.5]);
    for i in 0..8 { for j in 0..8 {
        let (x, y) = (-50.0 + (i as f64 + 0.5) * 12.5, -50.0 + (j as f64 + 0.5) * 12.5);
        b = boolean(&b, &cylinder([x, y, 0.0], 2.0, 5.0, X, Y, Z), Op::Difference, 1).0;
    } }
    b
}
fn top_hole_edges(b: &Body) -> Vec<Id<Edge>> {
    b.edges.ids().filter(|&e| { let ed = b.edges.get(e); ed.v[0] == ed.v[1] && b.vertices.get(ed.v[0]).p[2] > 0.0 }).collect()
}

#[test] #[ignore] fn bench_cases() {
    let b = block([0.0; 3], [10.0; 3]);
    let edges: Vec<_> = b.edges.ids().collect();
    let (t, f) = min_of_5(|| fillet(&b, &edges, 2.0).unwrap());
    eprintln!("fillet_box      {t:8.3} ms (OCCT 10.456)  faces {}", f.faces.len());
    let (t, c) = min_of_5(|| chamfer(&b, &edges, 2.0).unwrap());
    eprintln!("chamfer_box     {t:8.3} ms (OCCT 10.0)  faces {}", c.faces.len());
    // validity at full size; volumes are compared at a = 2 in blend_plane
    for (n, x) in [("fillet_box", &f), ("chamfer_box", &c)] { let r = brep::check::check(x, 9, 1); eprintln!("{n}: check violations {}", r.violations()); assert_eq!(r.violations(), 0); }
    // volumes at full size: chamfer exactly (planes only), fillet by mesh against the closed form (OCCT 7804.69611)
    let faces: Vec<Id<Face>> = c.shell_faces().collect();
    let (vc, _) = brep::mesh::volume(&c, &faces);
    eprintln!("chamfer_box volume {vc:.9} (exact 7568)");
    assert!((vc - 7568.0).abs() < 1e-6);
    let faces: Vec<Id<Face>> = f.shell_faces().collect();
    let (m, _) = brep::tess::tessellate(&f, &faces, &brep::tess::Opts { chord: 1e-3, ..Default::default() }, 1);
    let (vf, open) = (brep::tess::mesh_volume(&m), brep::tess::open_edges(&m));
    let exact = { let (a, r): (f64, f64) = (20.0, 2.0); let c = a - 2.0 * r; c * c * c + 6.0 * r * c * c + 3.0 * PI * r * r * c + 4.0 / 3.0 * PI * r * r * r };
    eprintln!("fillet_box volume {vf:.6} (mesh, chord 1e-3) closed form {exact:.6}, open {open:?}");
    assert_eq!(open, (0, 0));
    assert!((vf - exact).abs() < 1e-4 * exact);
    let t0 = std::time::Instant::now();
    let plate = plate_8();
    eprintln!("bool_plate_8 built in {:?}: {}", t0.elapsed(), plate.stats());
    let top = top_hole_edges(&plate);
    assert_eq!(top.len(), 64);
    let (t, p) = min_of_5(|| fillet(&plate, &top, 0.5).unwrap());
    eprintln!("fillet_plate_holes {t:8.3} ms (OCCT 96.046)  faces {}", p.faces.len());
    let r = brep::check::check(&p, 9, 1);
    eprintln!("fillet_plate_holes: check violations {}", r.violations());
    assert_eq!(r.violations(), 0);
    // volume: closed form (Pappus on the removed corner of each hole) against the mesh, and against OCCT's measured one
    let (big, rr) = (2.0f64, 0.5f64);
    let per_hole = 2.0 * PI * (big * rr * rr + rr * rr * rr / 2.0 - PI * rr * rr * (big + rr) / 4.0 + rr * rr * rr / 3.0);
    let closed = 100.0 * 100.0 * 5.0 - 64.0 * PI * big * big * 5.0 - 64.0 * per_hole;
    let faces: Vec<Id<Face>> = p.shell_faces().collect();
    let t = std::time::Instant::now();
    let (m, st) = brep::tess::tessellate(&p, &faces, &brep::tess::Opts { chord: 2e-3, ..Default::default() }, 1);
    let (vm, open) = (brep::tess::mesh_volume(&m), brep::tess::open_edges(&m));
    eprintln!("fillet_plate_holes: mesh {:?} tris {} open {:?} coarse {} volume {vm:.4}; closed form {closed:.4}; OCCT 45933.2037", t.elapsed(), m.tri.len(), open, st.coarse);
    assert_eq!(open, (0, 0));
    assert!((vm - closed).abs() < 5e-5 * closed);
    assert!((closed - 45933.2037).abs() < 1e-3);
}
