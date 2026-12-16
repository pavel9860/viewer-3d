//! The shared test kit of the brep suites (one module, `mod common;` in each test file): constants, the validator +
//! exact volume/area + tessellation checks (`assert_ok`, `assert_tol`), the blend suites' watertight checks
//! (`assert_valid`), fingerprints of bodies, and small shared helpers.
#![allow(dead_code)]
use brep::geom::*;
use brep::tess::{mesh_volume, open_edges, tessellate, Opts};
use brep::topo::*;
use brep::trim::area;

pub const PI: f64 = std::f64::consts::PI;
pub const X: V = [1.0, 0.0, 0.0];
pub const Y: V = [0.0, 1.0, 0.0];
pub const Z: V = [0.0, 0.0, 1.0];
pub const O: V = [0.0; 3];

/// surface area: ∫∫ |Su × Sv| over every face's parameter-space triangulation (degree-5 rule, 3 levels of 4-fold splits)
pub fn surface_area(b: &Body) -> f64 {
    const R: [(f64, f64, f64); 7] = [
        (1.0 / 3.0, 1.0 / 3.0, 0.225),
        (0.059715871789770, 0.470142064105115, 0.132394152788506), (0.470142064105115, 0.059715871789770, 0.132394152788506), (0.470142064105115, 0.470142064105115, 0.132394152788506),
        (0.797426985353087, 0.101286507323456, 0.125939180544827), (0.101286507323456, 0.797426985353087, 0.125939180544827), (0.101286507323456, 0.101286507323456, 0.125939180544827)];
    fn tri(s: &dyn Surf, t: [[f64; 2]; 3], depth: u32) -> f64 {
        if depth > 0 {
            let m = |p: [f64; 2], q: [f64; 2]| [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
            let (ab, bc, ca) = (m(t[0], t[1]), m(t[1], t[2]), m(t[2], t[0]));
            return [[t[0], ab, ca], [ab, t[1], bc], [ca, bc, t[2]], [ab, bc, ca]].iter().map(|k| tri(s, *k, depth - 1)).sum();
        }
        let jac = ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[1][1] - t[0][1]) * (t[2][0] - t[0][0])).abs() / 2.0;
        R.iter().map(|&(l1, l2, w)| { let l3 = 1.0 - l1 - l2; let d = s.ev(l1 * t[0][0] + l2 * t[1][0] + l3 * t[2][0], l1 * t[0][1] + l2 * t[1][1] + l3 * t[2][1]); w * norm(cross(d.u, d.v)) }).sum::<f64>() * jac
    }
    b.faces.ids().map(|f| {
        let tr = brep::mesh::face_trim(b, f);
        let s = b.faces.get(f).surface.as_ref();
        let polys = tr.polygons();
        let (outer, holes): (Vec<_>, Vec<_>) = polys.iter().partition(|p| area(p) > 0.0);
        outer.iter().map(|o| {
            let hs: Vec<Vec<[f64; 2]>> = holes.iter().filter(|h| brep::trim::in_poly(h[0], o)).map(|h| h.to_vec()).collect();
            let rings: Vec<Vec<[f64; 2]>> = std::iter::once(o.to_vec()).chain(hs).collect();
            let (pts, ts) = brep::tri::triangulate(&rings);
            ts.iter().map(|t| tri(s, [tr.raw(pts[t[0]]), tr.raw(pts[t[1]]), tr.raw(pts[t[2]])], 3)).sum::<f64>()
        }).sum::<f64>()
    }).sum()
}

#[derive(Debug)]
pub struct Row { pub violations: usize, pub vol: f64, pub area: f64, pub open: (usize, usize), pub mesh_vol: f64, pub tris: usize, pub lost: usize, pub coarse: usize, pub empty: usize }

/// checks a body against its closed-form volume and area; tessellates at `chord`
pub fn verify(name: &str, b: &Body, vol: f64, area: f64, chord: f64) -> Row {
    let t0 = std::time::Instant::now();
    let r = brep::check::check(b, 9, 1);
    let faces: Vec<Id<Face>> = b.faces.ids().collect();
    let (v, lost) = brep::mesh::volume(b, &faces);
    let t1 = t0.elapsed();
    let a = surface_area(b);
    let t2 = t0.elapsed();
    let (m, st) = tessellate(b, &faces, &Opts { chord, ..Default::default() }, 1);
    eprintln!("  times: check+volume {t1:?}, area {:?}, tessellation {:?}", t2 - t1, t0.elapsed() - t2);
    let row = Row { violations: r.violations(), vol: v, area: a, open: open_edges(&m), mesh_vol: mesh_volume(&m), tris: m.tri.len(), lost, coarse: st.coarse, empty: st.empty };
    eprintln!("{name}: {r:?}\n  vol {v:.12} exact {vol:.12} rel {:.1e} | area {a:.12} exact {area:.12} rel {:.1e} | mesh vol rel {:.1e} (chord bound {:.1e}) open {:?} tris {} lost {lost} coarse {} empty {}",
        (v - vol).abs() / vol, (a - area).abs() / area, (row.mesh_vol - vol).abs() / vol, chord * area / vol, row.open, row.tris, st.coarse, st.empty);
    row
}
/// asserts every property the suites share
pub fn assert_ok(name: &str, b: &Body, vol: f64, area: f64, chord: f64) { assert_tol(name, b, vol, area, chord, 1e-9) }
/// as `assert_ok` with the relative tolerance of volume and area (the reference area here is a fixed-order quadrature over
/// the face triangulation, so its error depends on the triangulation's shape; the exact integrals are checked to 1e-11
/// at every scale in tess_scale_seam.rs)
pub fn assert_tol(name: &str, b: &Body, vol: f64, area: f64, chord: f64, tol: f64) {
    let r = verify(name, b, vol, area, chord);
    assert_eq!(r.violations, 0, "{name}: checker violations");
    assert_eq!(r.lost, 0, "{name}: faces that lost area in triangulation");
    assert!((r.vol - vol).abs() <= tol * vol, "{name}: volume {} vs {vol}", r.vol);
    assert!((r.area - area).abs() <= tol * area, "{name}: area {} vs {area}", r.area);
    assert_eq!((r.open, r.coarse, r.empty), ((0, 0), 0, 0), "{name}: mesh not closed / coarse / empty faces");
    // the mesh follows the surface within the chord: its volume differs from the exact one by at most area * chord
    assert!((r.mesh_vol - vol).abs() <= area * chord, "{name}: mesh volume {} vs {vol}", r.mesh_vol);
    assert!(r.tris < 12000, "{name}: {} triangles at chord {chord} (runaway refinement)", r.tris);
}

/// the edges whose two end points are both on the given side of a plane test
pub fn edges_where(b: &Body, f: impl Fn(V, V) -> bool) -> Vec<Id<Edge>> {
    b.edges.iter().filter(|(_, e)| f(b.vertices.get(e.v[0]).p, b.vertices.get(e.v[1]).p)).map(|(i, _)| i).collect()
}

#[derive(Debug)]
pub struct ClosedRow { pub violations: usize, pub open: (usize, usize), pub volume: f64, pub exact: f64, pub lost: usize, pub empty: usize, pub coarse: usize }

/// validates the body, tessellates it at `chord` (all faces, 1 thread) and returns the mesh volume
pub fn verify_closed(name: &str, b: &Body, chord: f64) -> ClosedRow {
    let r = brep::check::check(b, 9, 1);
    let faces: Vec<Id<Face>> = b.shell_faces().collect();
    let (m, st) = tessellate(b, &faces, &Opts { chord, ..Default::default() }, 1);
    let t = std::time::Instant::now();
    let (exact, lost) = brep::mesh::volume(b, &faces);
    let row = ClosedRow { violations: r.violations(), open: open_edges(&m), volume: mesh_volume(&m), exact, lost, empty: st.empty, coarse: st.coarse };
    eprintln!("{name}: {} faces, check {r:?}\n  exact volume {exact:.12} (lost {lost}, {:?}) mesh volume {:.9} open {:?} tris {} empty {} coarse {}", faces.len(), t.elapsed(), row.volume, row.open, m.tri.len(), st.empty, st.coarse);
    row
}

/// the body is valid and watertight and its mesh meets the chord; returns the exact volume
pub fn assert_valid(name: &str, b: &Body, chord: f64) -> f64 { assert_valid_with(name, b, chord, true) }
/// as `assert_valid`; `fine = false` accepts faces the mesher reports as not converged to the chord (the mesh
/// is still closed and its volume is compared with the exact one)
pub fn assert_valid_with(name: &str, b: &Body, chord: f64, fine: bool) -> f64 {
    let mut r = verify_closed(name, b, chord);
    if !fine { r.coarse = 0; }
    assert_eq!(r.violations, 0, "{name}: check violations");
    assert_eq!(r.open, (0, 0), "{name}: open or non-manifold mesh edges");
    assert_eq!((r.empty, r.coarse, r.lost), (0, 0, 0), "{name}: faces without triangles, too coarse, or losing area");
    assert!((r.volume - r.exact).abs() <= 1e-3 * r.exact.abs(), "{name}: mesh volume {} far from exact {}", r.volume, r.exact);
    r.exact
}

/// everything about a result that decides equality of two runs (different worker counts must give the same)
pub fn fingerprint(b: &Body) -> Vec<u64> {
    let mut h = vec![b.faces.len() as u64, b.edges.len() as u64, b.vertices.len() as u64];
    for (_, v) in b.vertices.iter() { h.extend(v.p.iter().map(|x| x.to_bits())); }
    for (_, e) in b.edges.iter() { h.extend([e.v[0].0 as u64, e.v[1].0 as u64, e.t[0].to_bits(), e.t[1].to_bits()]); }
    for (_, f) in b.faces.iter() { h.extend([f.sense as u64, f.origin.src as u64]); }
    h
}
pub fn cyl(c: V, r: f64, h: f64) -> Body { brep::make::cylinder(c, r, h, X, Y, Z) }
pub fn close(got: f64, want: f64, rel: f64, what: &str) { assert!((got - want).abs() <= rel * want.abs(), "{what}: got {got:.12} want {want:.12}"); }

/// seeded random placements for the property tests
pub fn rand_vec(r: &mut testkit::Rng, lo: f64, hi: f64) -> V { [testkit::range(r, lo, hi), testkit::range(r, lo, hi), testkit::range(r, lo, hi)] }
/// rows of a random proper rotation
pub fn rand_rot(r: &mut testkit::Rng) -> [V; 3] {
    let axis = loop { let a = rand_vec(r, -1.0, 1.0); if norm(a) > 0.2 { break a; } };
    brep::xform::axis_angle(axis, testkit::range(r, 0.0, 2.0 * PI))
}
/// the body moved by a random rigid motion (identity for `None`)
pub fn moved(b: &Body, r: &mut testkit::Rng) -> Body { let rt = rand_rot(r); brep::xform::transform(b, rt, rand_vec(r, -3.0, 3.0)).unwrap() }
/// exact volume and area of all faces (the kernel's own integrals), asserting that no face was lost
pub fn exact_va(b: &Body) -> (f64, f64) {
    let f: Vec<Id<Face>> = b.shell_faces().collect();
    let ((v, lv), (a, la)) = (brep::mesh::volume(b, &f), brep::mesh::area_of(b, &f));
    assert_eq!((lv, la), (0, 0), "faces whose boundary could not be integrated");
    (v, a)
}

/// STEP text of axis-aligned boxes (centre, half sizes) as MANIFOLD_SOLID_BREPs with planes and lines: a file the
/// importer must read back as closed shells of 6 faces each
pub fn step_boxes(boxes: &[(V, V)]) -> String {
    let mut e: Vec<String> = vec![];
    let mut add = |s: String| { e.push(format!("#{}={s};", e.len() + 1)); e.len() };
    let (mut solids, mut all_axes) = (vec![], std::collections::HashMap::new());
    for &(c, h) in boxes {
        let pts: Vec<usize> = (0..8).map(|i| { let p = [0, 1, 2].map(|k| c[k] + if i >> k & 1 == 1 { h[k] } else { -h[k] }); add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2])) }).collect();
        let vs: Vec<usize> = pts.iter().map(|&p| add(format!("VERTEX_POINT('',#{p})"))).collect();
        let mut edge = std::collections::HashMap::new();
        for a in 0..8usize { #[allow(clippy::needless_range_loop)] for k in 0..3 { if a >> k & 1 == 0 {
            let b = a | 1 << k;
            let dir = add(format!("DIRECTION('',({:?},{:?},{:?}))", (k == 0) as u8 as f64, (k == 1) as u8 as f64, (k == 2) as u8 as f64));
            let vec = add(format!("VECTOR('',#{dir},{:?})", 2.0 * h[k]));
            let line = add(format!("LINE('',#{},#{vec})", pts[a]));
            edge.insert((a, b), add(format!("EDGE_CURVE('',#{},#{},#{line},.T.)", vs[a], vs[b])));
        } } }
        let mut faces = vec![];
        for k in 0..3 { for s in [0usize, 1] {
            let (a, b) = ((k + 1) % 3, (k + 2) % 3);
            // corners counter-clockwise about +e_k (a, b, k right-handed); reversed for the low face
            let corner = |i: usize, j: usize| i << a | j << b | s << k;
            let mut ring = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
            if s == 0 { ring.reverse(); }
            let oes: Vec<String> = (0..4).map(|i| { let (p, q) = (ring[i], ring[(i + 1) % 4]); let fwd = p < q; format!("#{}", add(format!("ORIENTED_EDGE('',*,*,#{},{})", edge[&(p.min(q), p.max(q))], if fwd { ".T." } else { ".F." }))) }).collect();
            let lp = add(format!("EDGE_LOOP('',({}))", oes.join(",")));
            let bound = add(format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
            let (o, zd, xd) = (pts[corner(0, 0)], [(k == 0) as u8 as f64, (k == 1) as u8 as f64, (k == 2) as u8 as f64].map(|x| x * if s == 1 { 1.0 } else { -1.0 }), [(a == 0) as u8 as f64, (a == 1) as u8 as f64, (a == 2) as u8 as f64]);
            let key = format!("{zd:?}{xd:?}");
            let (zd_id, xd_id) = (*all_axes.entry(format!("z{key}")).or_insert_with(|| add(format!("DIRECTION('',({:?},{:?},{:?}))", zd[0], zd[1], zd[2]))), *all_axes.entry(format!("x{key}")).or_insert_with(|| add(format!("DIRECTION('',({:?},{:?},{:?}))", xd[0], xd[1], xd[2]))));
            let ax = add(format!("AXIS2_PLACEMENT_3D('',#{o},#{zd_id},#{xd_id})"));
            let pl = add(format!("PLANE('',#{ax})"));
            faces.push(format!("#{}", add(format!("ADVANCED_FACE('',(#{bound}),#{pl},.T.)"))));
        } }
        let sh = add(format!("CLOSED_SHELL('',({}))", faces.join(",")));
        solids.push(add(format!("MANIFOLD_SOLID_BREP('',#{sh})")));
    }
    format!("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\nFILE_SCHEMA(('AP214'));\nENDSEC;\nDATA;\n{}\nENDSEC;\nEND-ISO-10303-21;\n", e.join("\n"))
}

/// STEP text of a capped cylinder about the z axis through `c` (radius r, half height h): two planar caps and a
/// cylindrical lateral face with a seam line, circles as closed edges
pub fn step_cylinder(c: V, r: f64, h: f64) -> String {
    let mut e: Vec<String> = vec![];
    let mut add = |s: String| { e.push(format!("#{}={s};", e.len() + 1)); e.len() };
    let pt = |add: &mut dyn FnMut(String) -> usize, p: V| add(format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", p[0], p[1], p[2]));
    let dir = |add: &mut dyn FnMut(String) -> usize, p: V| add(format!("DIRECTION('',({:?},{:?},{:?}))", p[0], p[1], p[2]));
    let (zlo, zhi) = ([c[0], c[1], c[2] - h], [c[0], c[1], c[2] + h]);
    let (plo, phi) = (pt(&mut add, [zlo[0] + r, zlo[1], zlo[2]]), pt(&mut add, [zhi[0] + r, zhi[1], zhi[2]]));
    let (vlo, vhi) = (add(format!("VERTEX_POINT('',#{plo})")), add(format!("VERTEX_POINT('',#{phi})")));
    let (dx, dz) = (dir(&mut add, X), dir(&mut add, Z));
    let axis = |add: &mut dyn FnMut(String) -> usize, o: V, z: usize| { let p = pt(add, o); add(format!("AXIS2_PLACEMENT_3D('',#{p},#{z},#{dx})")) };
    let (alo, ahi, amid) = (axis(&mut add, zlo, dz), axis(&mut add, zhi, dz), axis(&mut add, c, dz));
    let (clo, chi) = (add(format!("CIRCLE('',#{alo},{r:?})")), add(format!("CIRCLE('',#{ahi},{r:?})")));
    let v = add(format!("VECTOR('',#{dz},{:?})", 2.0 * h));
    let seam = add(format!("LINE('',#{plo},#{v})"));
    let (elo, ehi) = (add(format!("EDGE_CURVE('',#{vlo},#{vlo},#{clo},.T.)")), add(format!("EDGE_CURVE('',#{vhi},#{vhi},#{chi},.T.)")));
    let es = add(format!("EDGE_CURVE('',#{vlo},#{vhi},#{seam},.T.)"));
    let oe = |add: &mut dyn FnMut(String) -> usize, e: usize, fwd: bool| add(format!("ORIENTED_EDGE('',*,*,#{e},{})", if fwd { ".T." } else { ".F." }));
    let lp = |add: &mut dyn FnMut(String) -> usize, oes: &[usize]| { let l = add(format!("EDGE_LOOP('',({}))", oes.iter().map(|o| format!("#{o}")).collect::<Vec<_>>().join(","))); add(format!("FACE_OUTER_BOUND('',#{l},.T.)")) };
    // lateral (normal outward): bottom circle ccw, seam up, top circle clockwise, seam down
    let o = [oe(&mut add, elo, true), oe(&mut add, es, true), oe(&mut add, ehi, false), oe(&mut add, es, false)];
    let (b_side, cyl) = (lp(&mut add, &o), add(format!("CYLINDRICAL_SURFACE('',#{amid},{r:?})")));
    let side = add(format!("ADVANCED_FACE('',(#{b_side}),#{cyl},.T.)"));
    let (b_bot, b_top) = { let o = oe(&mut add, elo, false); let bb = lp(&mut add, &[o]); let o = oe(&mut add, ehi, true); (bb, lp(&mut add, &[o])) };
    let (pbot, ptop) = (add(format!("PLANE('',#{alo})")), add(format!("PLANE('',#{ahi})")));
    // the bottom cap faces -z: its plane normal is +z, so the face is reversed
    let bot = add(format!("ADVANCED_FACE('',(#{b_bot}),#{pbot},.F.)"));
    let top = add(format!("ADVANCED_FACE('',(#{b_top}),#{ptop},.T.)"));
    let sh = add(format!("CLOSED_SHELL('',(#{side},#{bot},#{top}))"));
    add(format!("MANIFOLD_SOLID_BREP('',#{sh})"));
    format!("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\nFILE_SCHEMA(('AP214'));\nENDSEC;\nDATA;\n{}\nENDSEC;\nEND-ISO-10303-21;\n", e.join("\n"))
}
