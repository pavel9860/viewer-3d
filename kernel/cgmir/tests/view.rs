//! The viewer's geometry of a B-rep (cgmir::view): triangles sorted into face groups.
use cgmir::view::geometry;

const CUBE: &[u8] = include_bytes!("data/synthetic_cube.cgmir");

#[test]
fn the_cube_is_triangles_in_six_face_groups() {
    let g = geometry(CUBE, 1).unwrap();
    assert!(g.tri.len() / 3 >= 12);
    assert_eq!(g.face_tris.len(), 6);
    assert_eq!(g.face_tris.iter().sum::<u32>() as usize, g.tri.len() / 3);
    assert!(g.tri.iter().all(|&i| (i as usize) < g.pos.len() / 3));
    assert_eq!(g.failed, 0);
}

#[test]
fn the_same_input_gives_the_same_geometry() {
    let (a, b) = (geometry(CUBE, 1).unwrap(), geometry(CUBE, 4).unwrap());
    assert_eq!((a.pos, a.tri, a.face_tris), (b.pos, b.tri, b.face_tris));
}

#[test]
fn damaged_ir_is_an_error() {
    assert!(geometry(&CUBE[..CUBE.len() / 2], 1).is_err());
    assert!(geometry(b"", 1).is_err());
}

// ---- the merged display file

use cgmir::view::{merge, Brep, Stored};

fn world(t: [f64; 3], s: f64, mirror: bool) -> [f64; 16] {
    [s, 0.0, 0.0, 0.0, 0.0, s, 0.0, 0.0, 0.0, 0.0, if mirror { -s } else { s }, 0.0, t[0], t[1], t[2], 1.0]
}
const TREE: &str = r#"{"warnings":["w"@WARN@],"instances":[{"tri":[0,1,0,0]},{"tri":[@T0@,@N0@],"face":[@F0@,@M0@]},{"tri":[@T1@,@N1@],"face":[@F1@,@M1@]}]}"#;

#[test]
fn stored_and_brep_parts_are_one_file_with_levels_normals_and_edges() {
    let stored = Stored { pos: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.], tri: vec![0, 1, 2], face: vec![0], faces: 1 };
    let breps = [
        Brep { ir: CUBE.to_vec(), world: world([5., 0., 0.], 1.0, false), warning: "a: exact B-rep only".into() },
        Brep { ir: CUBE.to_vec(), world: world([0., 5., 0.], 2.0, true), warning: "b: exact B-rep only".into() },
        Brep { ir: b"not an ir".to_vec(), world: world([0.; 3], 1.0, false), warning: "c: exact B-rep only".into() },
    ];
    let tree = TREE.replace("@WARN@", "@WARN@");
    let m = merge(Some(stored), &breps[..2], &tree.replace(",{\"tri\":[@T1@,@N1@],\"face\":[@F1@,@M1@]}", &format!(",{{\"tri\":[@T1@,@N1@],\"face\":[@F1@,@M1@]}}")), 3, cgmir::view::DENSITY, 1);
    let d = meshio::kins2::read(&m.bytes).unwrap();
    assert_eq!((d.parts, d.insts, d.levels), (3, 3, 4));
    assert_eq!(d.chunks[0][0].nt, 1);                      // the stored triangle
    assert!(d.chunks[0][0].nrm.is_none());                 // without normals
    for p in 1..3 { assert!(d.chunks[p][0].nrm.is_some(), "the B-rep part {p} has normals"); assert!(d.edges[p].is_some(), "and edges"); }
    assert_eq!(m.counts.len(), 2);
    assert!(m.counts.iter().all(|&(t, f)| t >= 12 && f == 6));
    assert_eq!(d.faces, 1 + 12);
    // the tree: ranges follow the placement order, nothing is left of the tokens, no warning was lost
    assert!(!d.tree.contains('@'), "{}", d.tree);
    assert!(d.tree.contains(&format!("\"tri\":[1,{}]", m.counts[0].0)));
    assert!(d.tree.contains(&format!("\"tri\":[{},{}]", 1 + m.counts[0].0, m.counts[1].0)));
    assert!(d.tree.contains("\"face\":[1,6]") && d.tree.contains("\"face\":[7,6]"));
    // levels: the error of each level is non-decreasing and level 0 is exact
    assert_eq!(d.chunks[0][0].err, 0.0);
    for k in 1..4 { assert!(d.chunks[0][k].err >= d.chunks[0][k - 1].err); }
}

#[test]
fn a_part_that_cannot_be_meshed_keeps_its_warning_and_an_empty_range() {
    let breps = [Brep { ir: b"damaged".to_vec(), world: world([0.; 3], 1.0, false), warning: "c: exact B-rep only".into() }];
    let m = merge(None, &breps, r#"{"warnings":[@WARN0@],"i":[{"tri":[@T0@,@N0@],"face":[@F0@,@M0@]}]}"#, 0, cgmir::view::DENSITY, 1);
    assert_eq!(m.counts, vec![(0, 0)]);
    let d = meshio::kins2::read(&m.bytes).unwrap();
    assert_eq!(d.parts, 0);
    assert!(d.tree.contains(r#""warnings":["c: exact B-rep only"]"#) && d.tree.contains(r#""tri":[0,0]"#), "{}", d.tree);
}

#[test]
fn without_levels_the_file_has_one_and_a_lone_brep_part_is_the_only_part() {
    let breps = [Brep { ir: CUBE.to_vec(), world: world([0.; 3], 1.0, false), warning: String::new() }];
    let (a, b) = (merge(None, &breps, "{}", 0, cgmir::view::DENSITY, 1), merge(None, &breps, "{}", 10, cgmir::view::DENSITY, 1));
    let (da, db) = (meshio::kins2::read(&a.bytes).unwrap(), meshio::kins2::read(&b.bytes).unwrap());
    assert_eq!((da.parts, da.insts, da.levels), (1, 1, 1));
    assert_eq!(db.levels, 11);
    assert!(a.bytes.len() < b.bytes.len());
    assert_eq!(a.counts, b.counts);
}

#[test]
fn a_small_part_stores_its_levels_once() {
    let breps = [Brep { ir: CUBE.to_vec(), world: world([0.; 3], 1.0, false), warning: String::new() }];
    let (a, b) = (merge(None, &breps, "{}", 0, cgmir::view::DENSITY, 1), merge(None, &breps, "{}", 10, cgmir::view::DENSITY, 1));
    // 84 triangles: below the threshold, so ten more levels cost ten table entries and no data
    assert_eq!(b.bytes.len() - a.bytes.len(), 10 * 32);
    let t = meshio::kins2::table(&b.bytes).unwrap();
    let chunks: Vec<_> = t.iter().filter(|e| &e.tag == b"CHNK").collect();
    assert_eq!(chunks.len(), 11);
    assert!(chunks.iter().all(|e| e.at == chunks[0].at && e.len == chunks[0].len && e.b == chunks[0].b));
    let d = meshio::kins2::read(&b.bytes).unwrap();
    assert_eq!(d.chunks[0][10].nt, d.chunks[0][0].nt);
}

// ---- tessellation density as plain options (T2.7)

use brep::tess::Density;
use cgmir::view::{geometry_with, DENSITY};

#[test]
fn the_default_density_is_what_the_hashes_and_files_are_made_at() {
    // STEP: 1e-3 of the diagonal with edges at 0.1 of that; CGM parts: the edges at the faces' tolerance. Changing any of these is
    // user decision U3 (PLAN.md T2.7) and changes every mesh hash.
    assert_eq!(Density::default(), Density { sag_rel: 1e-3, edge_ratio: 0.1 });
    assert_eq!(DENSITY, Density { sag_rel: 1e-3, edge_ratio: 1.0 });
    let (a, b) = (geometry(CUBE, 1).unwrap(), geometry_with(CUBE, DENSITY, 1).unwrap());
    assert_eq!((a.pos, a.tri, a.face_tris), (b.pos, b.tri, b.face_tris));
}

#[test]
fn a_finer_edge_ratio_cannot_make_a_flat_part_coarser() {
    let n = |d: Density| geometry_with(CUBE, d, 1).unwrap().tri.len();
    assert!(n(Density { edge_ratio: 0.1, ..DENSITY }) >= n(DENSITY));
    assert!(n(Density { sag_rel: 1e-4, ..DENSITY }) >= n(DENSITY));
}
