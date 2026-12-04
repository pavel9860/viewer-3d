//! STEP writer: each body written, read back and compared (topology, geometry, volume, area, validator), and
//! written again to the same bytes.
use brep::blend::*;
use brep::boolean::*;
use brep::geom::*;
use brep::make::*;
use brep::roundtrip::compare;
use brep::step::{from_bytes_in, Units};
use brep::step_write::{write, Options, Schema};
use brep::topo::*;
use brep::xform::{rotate, translate};

const X: V = [1.0, 0.0, 0.0];
const Y: V = [0.0, 1.0, 0.0];
const Z: V = [0.0, 0.0, 1.0];

/// write, read back, compare; a second write must read back as the same body, and with `strict` be the same bytes.
/// The reader moves a plane's or cylinder's reference point to the middle of the face's window (rounding noise once
/// that is central), so bytes are only fixed for bodies whose placements it leaves exactly where they are.
fn round(name: &str, b: &Body, schema: Schema, strict: bool) {
    let opts = Options { schema, ..Default::default() };
    let w = write(b, &opts).unwrap();
    assert!(w.losses.is_empty(), "{name}: losses {}", w.losses);
    let again = write(b, &Options { workers: 1, ..opts.clone() }).unwrap();
    assert!(again.bytes == w.bytes, "{name}: one worker gave other bytes than four");
    let im = from_bytes_in(&w.bytes, 1, Units::Model).unwrap_or_else(|e| panic!("{name}: read back: {e}"));
    assert!(im.unsupported.is_empty(), "{name}: unsupported {:?}", im.unsupported);
    let c = compare(b, &im.body, 1);
    assert!(c.counts_equal(), "{name}: counts {:?}", c.counts);
    assert_eq!(c.topology, 0, "{name}: topology differs");
    assert!(c.vertex_dev < 1e-12 && c.edge_dev < 1e-9 && c.face_dev < 1e-9, "{name}: deviation vertex {:e} edge {:e} face {:e}", c.vertex_dev, c.edge_dev, c.face_dev);
    assert!(c.volume_err() < 1e-9 && c.area_err() < 1e-9, "{name}: volume {:?} area {:?}", c.volume, c.area);
    assert_eq!(c.violations, [c.violations[0], 0], "{name}: violations {:?}", c.violations);
    let w2 = write(&im.body, &opts).unwrap();
    if strict { assert!(w2.bytes == w.bytes, "{name}: the second write differs from the first"); }
    let im2 = from_bytes_in(&w2.bytes, 1, Units::Model).unwrap();
    let c2 = compare(&im.body, &im2.body, 1);
    assert!(c2.counts_equal() && c2.topology == 0 && c2.vertex_dev < 1e-12 && c2.edge_dev < 1e-12 && c2.face_dev < 1e-12 && c2.volume_err() < 1e-12, "{name}: the second write reads back as another body: {c2:?}");
}

#[test] fn primitives() {
    round("block", &block([1.0, 2.0, 3.0], [1.0, 2.0, 0.5]), Schema::Ap242, true);
    round("cylinder", &cylinder([0.0, 0.0, 1.0], 2.0, 3.0, X, Y, Z), Schema::Ap242, false);
    round("sphere", &sphere([1.0, 0.5, 0.25], 2.5).unwrap(), Schema::Ap242, true);
    round("torus", &torus([0.0; 3], 3.0, 1.0, X, Y, Z).unwrap(), Schema::Ap242, true);
    round("frustum", &cone([0.0; 3], 2.0, 1.0, 3.0, X, Y, Z).unwrap(), Schema::Ap242, true);
    round("pointed cone", &cone([0.0; 3], 2.0, 0.0, 3.0, X, Y, Z).unwrap(), Schema::Ap242, true);
    round("cone opening downwards", &cone([0.0; 3], 0.0, 2.0, 3.0, X, Y, Z).unwrap(), Schema::Ap214, true);
}
#[test] fn placements() {
    let b = rotate(&translate(&cylinder([0.0; 3], 1.5, 2.0, X, Y, Z), [1.0, 2.0, 3.0]).unwrap(), [1.0, 2.0, 3.0], [1.0, 1.0, 0.0], 0.7).unwrap();
    round("moved cylinder", &b, Schema::Ap242, false);
    round("moved sphere", &rotate(&sphere([1.0, 0.0, 0.0], 1.0).unwrap(), [0.0; 3], [0.0, 1.0, 1.0], 0.3).unwrap(), Schema::Ap242, false);
}
#[test] fn profiles() {
    let p = Profile { o: [0.0; 3], x: X, y: Y, outer: Ring::circle([0.0, 0.0], 2.0), holes: vec![Ring::polygon(&[[0.5, 0.5], [1.0, 0.5], [1.0, 1.0], [0.5, 1.0]])] };
    round("extruded disc with a hole", &extrude(&p, [0.0, 0.0, 3.0]).unwrap(), Schema::Ap242, false);
    let r = Profile { o: [0.0; 3], x: X, y: Y, outer: Ring::polygon(&[[1.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0]]), holes: vec![] };
    round("revolved square", &revolve(&r, [0.0; 3], Y, 2.0 * std::f64::consts::PI).unwrap(), Schema::Ap242, false);
    round("partly revolved square", &revolve(&r, [0.0; 3], Y, 1.5).unwrap(), Schema::Ap242, false);
}
#[test] fn booleans_and_blends() {
    let plate = block([0.0; 3], [2.0, 2.0, 0.5]);
    let drilled = boolean(&plate, &cylinder([0.5, 0.0, 0.0], 0.3, 1.0, X, Y, Z), Op::Difference, 1).0;
    round("block with a hole", &drilled, Schema::Ap242, false);
    let tilted = boolean(&plate, &cylinder([0.0; 3], 0.6, 2.0, X, Z, mulv(Y, -1.0)), Op::Intersection, 1).0;
    round("block and a crossing cylinder", &tilted, Schema::Ap242, false);
    let edge = plate.edges.ids().next().unwrap();
    round("filleted block", &fillet(&plate, &[edge], 0.2).unwrap(), Schema::Ap242, false);
    round("chamfered block", &chamfer(&plate, &[edge], 0.2).unwrap(), Schema::Ap242, false);
}
#[test] fn names_and_text() {
    let b = block([0.0; 3], [1.0; 3]);
    let w = write(&b, &Options { name: "it's \u{e9}".into(), ..Default::default() }).unwrap();
    let t = String::from_utf8(w.bytes).unwrap();
    assert!(t.starts_with("ISO-10303-21;\nHEADER;\n") && t.ends_with("ENDSEC;\nEND-ISO-10303-21;\n"));
    assert!(t.contains("'it''s \\X2\\00E9\\X0\\'"), "{t}");
    assert!(t.contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING") && t.contains("MANIFOLD_SOLID_BREP('it''s \\X2\\00E9\\X0\\'"));
    // reals are STEP reals: a dot in the mantissa, an upper-case E
    let w = write(&block([1e-9, 0.0, 0.1], [1e18, 1e18, 1e18]), &Options::default()).unwrap();
    let t = String::from_utf8(w.bytes).unwrap();
    assert!(t.contains("1.E-9") && t.contains("1.E18") && !t.contains("e-") && !t.contains("1e"), "{}", &t[..600]);
}
/// `b` added to `a` as one more shell, its faces turned over when `flip` (every loop reversed, every sense inverted)
fn with_shell(a: &Body, b: &Body, flip: bool) -> Body {
    let mut r = a.clone();
    let (nv, ne, nc, nl, nf) = (r.vertices.len(), r.edges.len(), r.coedges.len(), r.loops.len(), r.faces.len());
    for (_, v) in b.vertices.iter() { r.vertices.push(v.clone()); }
    for (_, e) in b.edges.iter() { let mut e = e.clone(); e.v = e.v.map(|v| Id::new(v.ix() + nv)); r.edges.push(e); }
    for (_, c) in b.coedges.iter() { r.coedges.push(Coedge { edge: Id::new(c.edge.ix() + ne), sense: c.sense }); }
    for (_, l) in b.loops.iter() {
        let mut cs: Vec<Id<Coedge>> = l.coedges.iter().map(|c| Id::new(c.ix() + nc)).collect();
        if flip { cs.reverse(); for c in &cs { let ce = r.coedges.get_mut(*c); ce.sense = !ce.sense; } }
        r.loops.push(Loop { coedges: cs });
    }
    for (_, f) in b.faces.iter() { let mut f = f.clone(); f.loops = f.loops.iter().map(|l| Id::new(l.ix() + nl)).collect(); if flip { f.sense = !f.sense; } r.faces.push(f); }
    for (_, s) in b.shells.iter() { r.shells.push(Shell { faces: s.faces.iter().map(|f| Id::new(f.ix() + nf)).collect(), closed: s.closed }); }
    r
}
#[test] fn a_cavity_is_a_void_of_its_solid() {
    let b = with_shell(&block([0.0; 3], [3.0; 3]), &block([0.0; 3], [1.0; 3]), true);
    let w = write(&b, &Options::default()).unwrap();
    let t = String::from_utf8(w.bytes).unwrap();
    assert_eq!(t.matches("BREP_WITH_VOIDS(").count(), 1, "{t}");
    assert_eq!(t.matches("ORIENTED_CLOSED_SHELL(").count(), 1);
    assert_eq!(t.matches("MANIFOLD_SOLID_BREP(").count(), 0);
    assert_eq!(t.matches("=CLOSED_SHELL(").count(), 2);
    // two solids side by side are two solids
    let two = with_shell(&block([0.0; 3], [1.0; 3]), &block([5.0, 0.0, 0.0], [1.0; 3]), false);
    let t = String::from_utf8(write(&two, &Options::default()).unwrap().bytes).unwrap();
    assert_eq!((t.matches("BREP_WITH_VOIDS(").count(), t.matches("MANIFOLD_SOLID_BREP(").count()), (0, 2));
    // a turned-over shell with nothing around it is written as a solid and listed
    let w = write(&with_shell(&block([0.0; 3], [1.0; 3]), &block([5.0, 0.0, 0.0], [1.0; 3]), true), &Options::default()).unwrap();
    assert_eq!(w.losses.0.keys().copied().collect::<Vec<_>>(), ["void shell without an enclosing shell written as a solid"]);
}
#[test] fn many_workers_write_the_same_bytes() {
    let n = 900;
    let pts: Vec<[f64; 2]> = (0..n).map(|i| { let a = 2.0 * std::f64::consts::PI * i as f64 / n as f64; [10.0 * a.cos(), 10.0 * a.sin()] }).collect();
    let b = extrude(&Profile { o: [0.0; 3], x: X, y: Y, outer: Ring::polygon(&pts), holes: vec![] }, [0.0, 0.0, 2.0]).unwrap();
    let one = write(&b, &Options { workers: 1, ..Default::default() }).unwrap();
    assert!(one.entities > 3 * 2048, "{} instances: several render chunks", one.entities);
    for workers in [2, 4] { assert!(write(&b, &Options { workers, ..Default::default() }).unwrap().bytes == one.bytes, "{workers} workers"); }
}

/// bodies of different size are different: the unmatched faces and edges count as topology differences
#[test] fn compare_notices_unmatched_faces() {
    let b = block([1.0, 2.0, 3.0], [1.0, 2.0, 0.5]);
    assert_eq!(compare(&b, &b, 1).topology, 0);
    let mut cut = b.clone();
    let (sid, _) = cut.shells.iter().next().unwrap();
    cut.shells.get_mut(sid).faces.pop();
    for (x, y) in [(&b, &cut), (&cut, &b)] { assert!(compare(x, y, 1).topology > 0, "a missing face is not a match"); }
}
