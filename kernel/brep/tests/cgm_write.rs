//! IR writer: each body written, read back through `Model::read`, meshed with the CGM mesher and compared with the
//! body's own mesh (closed, volume, area).
use brep::blend::*;
use brep::boolean::*;
use brep::cgm::Model;
use brep::cgm_mesh::{shown_shells, stats, tessellate};
use brep::cgm_write::{write, Options};
use brep::geom::*;
use brep::make::*;
use brep::topo::*;
use brep::xform::{rotate, translate};

const X: V = [1.0, 0.0, 0.0];
const Y: V = [0.0, 1.0, 0.0];
const Z: V = [0.0, 0.0, 1.0];

/// (volume, area) of the body's own mesh; the chord keeps every face below the 200,000 triangle budget of the refinement
fn own(b: &Body) -> (f64, f64) {
    let faces: Vec<Id<Face>> = b.shell_faces().collect();
    let (m, _) = brep::tess::tessellate(b, &faces, &brep::tess::Opts { chord: 5e-4, ..Default::default() }, 1);
    let area = m.tri.iter().map(|t| norm(cross(sub(m.pos[t[1] as usize], m.pos[t[0] as usize]), sub(m.pos[t[2] as usize], m.pos[t[0] as usize]))) / 2.0).sum();
    (brep::tess::mesh_volume(&m), area)
}

/// write, read back, mesh; returns the written losses' text
fn round(name: &str, b: &Body) -> String { round_to(name, b, own(b)) }

/// the same against the known volume and area
fn round_to(name: &str, b: &Body, want: (f64, f64)) -> String {
    let w = write(b, &Options::default()).unwrap();
    assert_eq!(w.skipped, 0, "{name}: faces not written");
    let m = Model::read(&w.bytes).unwrap_or_else(|e| panic!("{name}: read back: {e}"));
    assert!(m.bad_surface.iter().chain(&m.bad_pcurve).all(|x| x.is_none()), "{name}: unusable records");
    let mesh = tessellate(&m, 5e-4, &shown_shells(&m, true), 1);
    assert!(mesh.failed.is_empty(), "{name}: {:?}", mesh.failed);
    let s = stats(&mesh);
    assert_eq!((s.open_edges, s.nonmanifold_edges), (0, 0), "{name}: mesh is not closed");
    let (vol, area) = want;
    assert!((s.volume - vol).abs() <= 1e-3 * vol.abs(), "{name}: volume {} vs {vol}", s.volume);
    assert!((s.area - area).abs() <= 1e-3 * area, "{name}: area {} vs {area}", s.area);
    w.losses.to_string()
}

#[test] fn primitives() {
    use std::f64::consts::PI;
    let cone_area = |r0: f64, r1: f64, h: f64| PI * (r0 + r1) * (h * h + (r0 - r1) * (r0 - r1)).sqrt() + PI * (r0 * r0 + r1 * r1);
    let cone_vol = |r0: f64, r1: f64, h: f64| PI * h / 3.0 * (r0 * r0 + r0 * r1 + r1 * r1);
    assert_eq!(round("block", &block([1.0, 2.0, 3.0], [1.0, 2.0, 0.5])), "");
    for (name, b, want) in [
        ("cylinder", cylinder([0.0, 0.0, 1.0], 2.0, 3.0, X, Y, Z), (PI * 4.0 * 6.0, 2.0 * PI * 2.0 * 6.0 + 2.0 * PI * 4.0)),
        ("sphere", sphere([1.0, 0.5, 0.25], 2.5).unwrap(), (4.0 / 3.0 * PI * 15.625, 4.0 * PI * 6.25)),
        ("torus", torus([0.0; 3], 3.0, 1.0, X, Y, Z).unwrap(), (2.0 * PI * PI * 3.0, 4.0 * PI * PI * 3.0)),
        ("frustum", cone([0.0; 3], 2.0, 1.0, 3.0, X, Y, Z).unwrap(), (cone_vol(2.0, 1.0, 3.0), cone_area(2.0, 1.0, 3.0))),
        ("pointed cone", cone([0.0; 3], 2.0, 0.0, 3.0, X, Y, Z).unwrap(), (cone_vol(2.0, 0.0, 3.0), cone_area(2.0, 0.0, 3.0))),
        ("cone opening downwards", cone([0.0; 3], 0.0, 2.0, 3.0, X, Y, Z).unwrap(), (cone_vol(2.0, 0.0, 3.0), cone_area(2.0, 0.0, 3.0))),
    ] { assert_eq!(round_to(name, &b, want), "", "{name}"); }
}
#[test] fn placements() {
    let b = rotate(&translate(&cylinder([0.0; 3], 1.5, 2.0, X, Y, Z), [1.0, 2.0, 3.0]).unwrap(), [1.0, 2.0, 3.0], [1.0, 1.0, 0.0], 0.7).unwrap();
    round("moved cylinder", &b);
    round("moved sphere", &rotate(&sphere([1.0, 0.0, 0.0], 1.0).unwrap(), [0.0; 3], [0.0, 1.0, 1.0], 0.3).unwrap());
}
#[test] fn booleans_and_blends() {
    let plate = block([0.0; 3], [2.0, 2.0, 0.5]);
    let drilled = boolean(&plate, &cylinder([0.5, 0.0, 0.0], 0.3, 1.0, X, Y, Z), Op::Difference, 1).0;
    round("block with a hole", &drilled);
    let tilted = boolean(&plate, &cylinder([0.0; 3], 0.6, 2.0, X, Z, mulv(Y, -1.0)), Op::Intersection, 1).0;
    assert_eq!(round("block and a crossing cylinder", &tilted), "");
    let oblique = boolean(&plate, &rotate(&cylinder([0.0; 3], 0.6, 2.0, X, Y, Z), [0.0; 3], X, 0.5).unwrap(), Op::Difference, 1).0;
    let loss = round("block and an oblique cylinder", &oblique);
    // the cylinder cuts the plate's faces in curves that are no line or circle in UV: fitted, within the tolerance
    assert!(loss.contains("p-curve fitted by a Hermite spline") && loss.contains("e-"), "{loss}");
    let dev: f64 = loss.split("largest deviation ").nth(1).unwrap().split(')').next().unwrap().parse().unwrap();
    assert!(dev <= 1e-6, "{loss}");
    let edge = plate.edges.ids().next().unwrap();
    round("filleted block", &fillet(&plate, &[edge], 0.2).unwrap());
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
/// a cavity is a shell whose faces point into it: the volume is the solid's less the cavity's, both shells closed
#[test] fn a_cavity_keeps_its_volume() {
    let b = with_shell(&block([0.0; 3], [3.0; 3]), &sphere([0.0; 3], 1.0).unwrap(), true);
    let v = 216.0 - 4.0 / 3.0 * std::f64::consts::PI;
    round_to("block with a spherical cavity", &b, (v, 216.0 + 4.0 * std::f64::consts::PI));
}
