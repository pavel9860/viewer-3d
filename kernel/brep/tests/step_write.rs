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
    let again = write(b, &opts).unwrap();
    assert!(again.bytes == w.bytes, "{name}: the same body gave other bytes");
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
