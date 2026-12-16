//! Corner normals and B-rep edge polylines of the tessellation (`brep::mesh_attr`).
use brep::boolean::{boolean, Op};
use brep::geom::*;
use brep::make::{block, cylinder, extrude, sphere, Profile, Ring, Seg};
use brep::mesh_attr::{transfer_normals, EdgeKind};
use brep::tess::{tessellate, Mesh, Opts};
use brep::topo::*;
use std::collections::HashSet;

const X: V = [1.0, 0.0, 0.0];
const Y: V = [0.0, 1.0, 0.0];
const Z: V = [0.0, 0.0, 1.0];

fn mesh(b: &Body, chord: f64) -> Mesh {
    let faces: Vec<Id<Face>> = b.faces.ids().collect();
    let (m, st) = tessellate(b, &faces, &Opts { chord, ..Default::default() }, 2);
    assert_eq!((st.empty, st.coarse, st.bad_normals), (0, 0, 0), "{st:?}");
    m
}
fn v3(n: [f32; 3]) -> V { n.map(|x| x as f64) }
fn geo(m: &Mesh, t: usize) -> V { let p = |k: usize| m.pos[m.tri[t][k] as usize]; unit(cross(sub(p(1), p(0)), sub(p(2), p(0)))) }

/// every corner normal is a unit vector on the outward side of its triangle
fn assert_outward(m: &Mesh) {
    assert_eq!(m.nrm.len(), m.tri.len());
    for t in 0..m.tri.len() {
        let g = geo(m, t);
        for (k, &nk) in m.nrm[t].iter().enumerate() {
            let n = v3(nk);
            assert!((norm(n) - 1.0).abs() < 1e-6, "normal {n:?} not unit");
            // a facet of a curved face may differ from the surface normal by up to the face's turning over one facet
            assert!(dot(n, g) > 0.5, "triangle {t} corner {k}: normal {n:?} against facet {g:?}");
        }
    }
}

/// the edge polylines run on mesh vertices: the triangles meet exactly on them
fn assert_on_mesh(m: &Mesh) {
    let key = |p: V| p.map(f64::to_bits);
    let vs: HashSet<[u64; 3]> = m.pos.iter().map(|&p| key(p)).collect();
    for e in &m.edges { for &p in &e.pts { assert!(vs.contains(&key(p)), "edge {} point {p:?} is not a mesh vertex", e.id); } }
}

fn count(m: &Mesh, k: EdgeKind) -> usize { m.edges.iter().filter(|e| e.kind == k).count() }

#[test]
fn block_has_flat_normals_and_twelve_sharp_edges() {
    let b = block([0.0; 3], [1.0, 2.0, 3.0]);
    let m = mesh(&b, 1e-3);
    assert_outward(&m);
    // planes: the normal is the facet normal
    for t in 0..m.tri.len() { for k in 0..3 { assert!(dot(v3(m.nrm[t][k]), geo(&m, t)) > 1.0 - 1e-6); } }
    assert_eq!((count(&m, EdgeKind::Sharp), count(&m, EdgeKind::Smooth), count(&m, EdgeKind::Boundary)), (12, 0, 0));
    for e in &m.edges { assert!(e.faces[0] != e.faces[1] && e.faces[1] != u32::MAX); }
    assert_on_mesh(&m);
}

#[test]
fn cylinder_normals_are_radial_and_seam_is_dropped() {
    let (r, h) = (0.5, 2.0);
    let b = cylinder([0.0; 3], r, h, X, Y, Z);
    let m = mesh(&b, 1e-3);
    assert_outward(&m);
    let mut radial = 0;
    for t in 0..m.tri.len() { for k in 0..3 {
        let (p, n) = (m.pos[m.tri[t][k] as usize], v3(m.nrm[t][k]));
        if n[2].abs() < 0.5 {
            // the lateral face: the exact normal, to the f32 storage
            let want = unit([p[0], p[1], 0.0]);
            assert!(norm(sub(n, want)) < 1e-6, "{n:?} at {p:?}");
            radial += 1;
        } else { assert!((n[2].abs() - 1.0).abs() < 1e-6 && n[2] * (p[2] - 0.5 * h) > 0.0); }
    } }
    assert!(radial > 100);
    // the two circles, no seam line
    assert_eq!((count(&m, EdgeKind::Sharp), count(&m, EdgeKind::Smooth), count(&m, EdgeKind::Boundary)), (2, 0, 0));
    assert_on_mesh(&m);
}

#[test]
fn edges_are_finer_than_surfaces() {
    let b = cylinder([0.0; 3], 0.5, 2.0, X, Y, Z);
    let faces: Vec<Id<Face>> = b.faces.ids().collect();
    let pts = |ratio: f64| tessellate(&b, &faces, &Opts { chord: 1e-3, edge_ratio: ratio, ..Default::default() }, 1).0.edges.iter().map(|e| e.pts.len()).max().unwrap();
    let (fine, coarse) = (pts(0.1), pts(1.0));
    // sag ~ r (da)^2 / 8: ten times finer in sag is sqrt(10) times more points
    assert!(fine as f64 > 2.5 * coarse as f64 && (fine as f64) < 4.0 * coarse as f64, "{fine} vs {coarse}");
}

#[test]
fn sphere_poles_have_a_normal() {
    let b = sphere([1.0, 2.0, 3.0], 0.7).unwrap();
    let m = mesh(&b, 1e-3);
    assert_outward(&m);
    for t in 0..m.tri.len() { for k in 0..3 {
        let p = sub(m.pos[m.tri[t][k] as usize], [1.0, 2.0, 3.0]);
        assert!(norm(sub(v3(m.nrm[t][k]), unit(p))) < 1e-4, "{:?} at {p:?}", m.nrm[t][k]);
    } }
}

#[test]
fn tangent_faces_give_smooth_edges() {
    // a stadium: two planes joined by two half cylinders, extruded along z
    let ring = Ring { start: [0.0, -1.0], segs: vec![
        Seg::Line { end: [2.0, -1.0] }, Seg::Arc { end: [2.0, 1.0], center: [2.0, 0.0], ccw: true },
        Seg::Line { end: [0.0, 1.0] }, Seg::Arc { end: [0.0, -1.0], center: [0.0, 0.0], ccw: true }] };
    let b = extrude(&Profile { o: [0.0; 3], x: X, y: Y, outer: ring, holes: vec![] }, [0.0, 0.0, 1.0]).unwrap();
    let m = mesh(&b, 1e-3);
    assert_outward(&m);
    // four tangent edges along z; the eight edges of the top and bottom are sharp
    assert_eq!((count(&m, EdgeKind::Sharp), count(&m, EdgeKind::Smooth), count(&m, EdgeKind::Boundary)), (8, 4, 0));
    assert_on_mesh(&m);
}

#[test]
fn open_surface_edges_are_boundaries() {
    let b = block([0.0; 3], [1.0, 1.0, 1.0]);
    let faces: Vec<Id<Face>> = b.faces.ids().take(1).collect();
    let m = tessellate(&b, &faces, &Opts::default(), 1).0;
    assert_eq!((count(&m, EdgeKind::Sharp), count(&m, EdgeKind::Boundary)), (0, 4));
    assert!(m.edges.iter().all(|e| e.faces == [0, u32::MAX]));
}

#[test]
fn reversed_faces_point_out_of_the_material() {
    // a block with a hole: the hole's wall (a reversed cylinder face) has its normal toward the axis
    let a = block([-1.0, -1.0, -1.0], [2.0, 2.0, 2.0]);
    let c = cylinder([0.0, 0.0, -2.0], 0.4, 4.0, X, Y, Z);
    let (r, _) = boolean(&a, &c, Op::Difference, 1);
    let m = mesh(&r, 1e-3);
    assert_outward(&m);
    let wall = (0..m.tri.len()).filter(|&t| (0..3).all(|k| { let p = m.pos[m.tri[t][k] as usize]; (p[0].hypot(p[1]) - 0.4).abs() < 1e-9 })).count();
    assert!(wall > 20);
    for t in 0..m.tri.len() { for k in 0..3 {
        let p = m.pos[m.tri[t][k] as usize];
        if (p[0].hypot(p[1]) - 0.4).abs() < 1e-9 && m.nrm[t][k][2].abs() < 0.5 {
            assert!(norm(sub(v3(m.nrm[t][k]), unit([-p[0], -p[1], 0.0]))) < 1e-6);
        }
    } }
    assert_on_mesh(&m);
}

#[test]
fn level_normals_come_from_the_same_face() {
    let b = cylinder([0.0; 3], 0.5, 2.0, X, Y, Z);
    let m = mesh(&b, 1e-4);
    let lv = brep::simplify::levels(&m.pos, &m.tri, &m.face, &[1e-3, 4e-3], 2);
    assert!(!lv.is_empty());
    for l in &lv {
        let n = transfer_normals(&m, &l.pos, &l.tri, &l.tag, 2);
        assert_eq!(n.len(), l.tri.len());
        let lm = Mesh { pos: l.pos.clone(), tri: l.tri.clone(), face: l.tag.clone(), nrm: n, ..Default::default() };
        for t in 0..lm.tri.len() { for k in 0..3 {
            let (p, n) = (lm.pos[lm.tri[t][k] as usize], v3(lm.nrm[t][k]));
            assert!((norm(n) - 1.0).abs() < 1e-6);
            if n[2].abs() < 0.5 {
                // the side: within a facet step of the radial direction (no cap normal leaks in at the rim)
                assert!(dot(n, unit([p[0], p[1], 0.0])) > 0.99, "{n:?} at {p:?}");
            } else { assert!((n[2].abs() - 1.0).abs() < 1e-6); }
        } }
    }
}

#[test]
fn file_sections_are_skippable_and_consistent() {
    use meshio::kins2::{self, Scene};
    let b = cylinder([0.0; 3], 0.5, 2.0, X, Y, Z);
    let m = mesh(&b, 1e-4);
    let lv = brep::simplify::levels(&m.pos, &m.tri, &m.face, &[1e-3], 2);
    let ln: Vec<_> = lv.iter().map(|l| transfer_normals(&m, &l.pos, &l.tri, &l.tag, 2)).collect();
    let levels = lv.iter().zip(&ln).map(|(l, n)| kins2::level_of(l, n)).collect();
    let dir = std::env::temp_dir().join(format!("mesh_attr_{}", std::process::id()));
    let dir = dir.to_str().unwrap();
    kins2::write(dir, "c.kin2", &Scene::flat(&m, 1e-4, levels, 2.0, None, &[])).unwrap();
    let f = std::fs::read(format!("{dir}/c.kin2")).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    // the table: a box and a chunk per level, the edges, the instance; every section lies inside the file, none overlaps
    let t = kins2::table(&f).unwrap();
    let count = |tag: &[u8; 4]| t.iter().filter(|e| &e.tag == tag).count();
    assert_eq!((count(b"PBOX"), count(b"CHNK"), count(b"EDGE"), count(b"INST")), (1, 1 + lv.len(), 1, 1));
    let mut end = 0;
    for e in &t { assert!(e.at >= end && e.at + e.len <= f.len(), "{e:?}"); end = e.at + e.len; }
    // decoded: every level has its triangles and a normal at every corner; the edges keep their count and their contiguous points
    let d = kins2::read(&f).unwrap();
    assert_eq!(d.levels, 1 + lv.len());
    let want = [m.tri.len()].into_iter().chain(lv.iter().map(|l| l.tri.len())).collect::<Vec<_>>();
    for (c, w) in d.chunks[0].iter().zip(&want) { assert_eq!(c.nt, *w); assert_eq!(c.nrm.as_ref().map(|n| n.len()), Some(9 * w)); }
    let (pts, e) = d.edges[0].as_ref().unwrap();
    assert_eq!(e.len(), 6 * m.edges.len());
    let mut first = 0;
    for i in 0..m.edges.len() { assert_eq!(e[6 * i], first); first += e[6 * i + 1]; }
    assert_eq!(first as usize * 3, pts.len());
    // the face ids and edge records survive exactly
    assert_eq!(d.chunks[0][0].face, m.face);
    for (i, me) in m.edges.iter().enumerate() { assert_eq!((e[6 * i + 2], e[6 * i + 3], e[6 * i + 4], e[6 * i + 5]), (me.kind as u32, me.faces[0], me.faces[1], me.id)); }
}

/// at a pole the u speed is cos(v), 1e-16 and of either sign, not 0: the cross product is rounding noise there, and the
/// normal must be the limit toward the face whatever the sign of that noise
#[test]
fn normal_at_a_pole_is_the_limit_whichever_side_rounding_puts_it() {
    let ev = |q: [f64; 2]| {
        let (su, cu) = q[0].sin_cos();
        let (sv, cv) = q[1].sin_cos();
        D2 { p: [cv * cu, cv * su, sv], u: [-cv * su, cv * cu, 0.0], v: [-sv * cu, -sv * su, cv], uu: [0.0; 3], uv: [0.0; 3], vv: [0.0; 3] }
    };
    for v in [std::f64::consts::FRAC_PI_2 - 3e-16, std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2 + 3e-16, std::f64::consts::FRAC_PI_2 + 4.4e-16] {
        let n = brep::mesh_attr::surface_normal(&ev, [1.0, v], [1.0, 0.0]).unwrap();
        assert!(dot(n, Z) > 0.999999, "v = {v}: {n:?}");
    }
}

#[test]
fn level_normals_are_exact_on_the_surface() {
    // the nearest-vertex transfer is a facet step off the radial direction; the surface evaluated at the simplified vertex is exact
    let b = cylinder([0.0; 3], 0.5, 2.0, X, Y, Z);
    let faces: Vec<_> = b.faces.ids().collect();
    let m = mesh(&b, 1e-4);
    let lv = brep::simplify::levels(&m.pos, &m.tri, &m.face, &[4e-3, 1e-2], 2);
    assert!(!lv.is_empty());
    for l in &lv {
        let fb = transfer_normals(&m, &l.pos, &l.tri, &l.tag, 2);
        let (n, fell) = brep::mesh_attr::exact_normals(&b, &faces, &l.pos, &l.tri, &l.tag, 0.05, &fb, 2);
        assert_eq!(n.len(), l.tri.len());
        let mut sides = 0;
        for t in 0..l.tri.len() { for k in 0..3 {
            let (p, nn) = (l.pos[l.tri[t][k] as usize], v3(n[t][k]));
            assert!((norm(nn) - 1.0).abs() < 1e-5);
            if nn[2].abs() < 0.5 {
                // the side: radial at the vertex's nearest surface point (within the level's error of the vertex)
                let r = unit([p[0], p[1], 0.0]);
                assert!(dot(nn, r) > 0.999 || fell > 0, "{nn:?} at {p:?}");
                sides += 1;
            }
        } }
        assert!(sides > 0);
    }
}
