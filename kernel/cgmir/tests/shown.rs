//! Which bodies of a CATPart's B-rep CATIA displays (the CATSeeBodyCont rule, `cgm_mesh::displayed_shells`).
//!
//! The always-run test uses the committed synthetic cube. The corpus test meshes the displayed shells of parts that have both a stored
//! tessellation and a B-rep and compares the area with the stored one; it needs the untracked samples (key -> path table
//! `samples/local_tests.tsv`, keys `cgm.shown.N`, `cgm.split.1`) and a built `cadcore/build/cadcli`, and says so and passes without them.
use cgmir::cgm::Model;
use cgmir::cgm_mesh::{displayed_shells, edge_bbox, is_reference_plane, shown_shells, stats, tessellate_with, SHOWN_LISTS};
use std::path::{Path, PathBuf};
use std::process::Command;

const CUBE: &[u8] = include_bytes!("data/synthetic_cube.cgmir");

#[test]
fn listed_bodies_decide_what_is_displayed() {
    let mut m = Model::read(CUBE).unwrap();
    assert_eq!(displayed_shells(&m), vec![0], "the cube's solid, listed or not");
    assert!(!is_reference_plane(&m, 0), "a solid is never a reference plane");
    // lists 0, 1 and 2 are shown; a body only in list 3 or 4 (or in none) is not listed, and a part with no listed body shows its solids
    for list in 0..5u32 {
        m.bodies[0].flags = 2 << list;
        assert_eq!(shown_shells(&m, true), vec![0], "no body listed as shown: every solid (list {list})");
        assert_eq!(2 << list & SHOWN_LISTS != 0, list < 3);
    }
    // a listed body with no shell shows nothing of the cube: the listed set decides, not the solids
    let mut other = Model::read(CUBE).unwrap();
    other.bodies[0].shells.clear();
    other.bodies[0].flags = 2;
    assert!(shown_shells(&other, true).is_empty());
}

fn samples() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples") }

fn key_path(key: &str) -> Option<PathBuf> {
    let t = std::fs::read_to_string(samples().join("local_tests.tsv")).ok()?;
    let rel = t.lines().filter(|l| !l.starts_with('#')).find_map(|l| { let (k, p) = l.split_once('\t')?; (k == key).then(|| p.trim().to_string()) })?;
    let p = samples().join(rel);
    p.exists().then_some(p)
}

fn field(json: &str, key: &str) -> Option<f64> {
    let at = json.find(&format!("\"{key}\":"))? + key.len() + 3;
    json[at..].split(|c| c == ',' || c == '}').next()?.parse().ok()
}

/// the displayed shells' area against the area of the stored tessellation, within 5 % (CATIA's mesh is coarser than ours)
#[test]
fn displayed_area_matches_the_stored_tessellation() {
    let cadcli = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cadcore/build/cadcli");
    let mut run = 0;
    for n in 1..=8 {
        let key = format!("cgm.shown.{n}");
        let Some(part) = key_path(&key) else { continue };
        if !cadcli.exists() { eprintln!("no cadcore/build/cadcli: {key} not checked"); return; }
        let ir = std::env::temp_dir().join(format!("cgm_shown_{}_{n}.cgmir", std::process::id()));
        let _ = std::fs::remove_file(&ir);
        let info = Command::new(&cadcli).arg("info").arg(&part).output().unwrap();
        let stored = field(&String::from_utf8_lossy(&info.stdout), "area").unwrap_or(0.0);
        let out = Command::new(&cadcli).arg("cgm").arg(&part).arg(&ir).output().unwrap();
        assert!(ir.exists(), "{key}: cadcli cgm wrote no IR: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let m = Model::read(&std::fs::read(&ir).unwrap()).unwrap();
        let _ = std::fs::remove_file(&ir);
        assert!(m.skipped.is_empty(), "{key}: {} records not decoded, first: {}", m.skipped.len(), m.skipped[0].why);
        let shells = displayed_shells(&m);
        assert!(shells.iter().all(|&s| !is_reference_plane(&m, s)), "{key}: a reference plane is displayed");
        let b = edge_bbox(&m, &shells);
        let diag = ((b[3] - b[0]).powi(2) + (b[4] - b[1]).powi(2) + (b[5] - b[2]).powi(2)).sqrt();
        let area = stats(&tessellate_with(&m, 1e-3 * diag, 1.0, &shells, 1)).area;
        assert!(stored > 0.0 && (area / stored - 1.0).abs() < 0.05, "{key}: displayed area {area} against the stored {stored}");
        run += 1;
    }
    if run == 0 { eprintln!("no cgm.shown.N keys in samples/local_tests.tsv: corpus not checked"); }
}

/// a part whose sheets' crossing points are ordered differently along two edge segments: splitting the triangles along one chain and then
/// the other used to repeat without end (87 million triangles, minutes); the mesh stays at a few million
#[test]
fn crossing_splits_terminate() {
    let cadcli = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cadcore/build/cadcli");
    let Some(part) = key_path("cgm.split.1") else { eprintln!("no cgm.split.1 key in samples/local_tests.tsv: not checked"); return };
    if !cadcli.exists() { eprintln!("no cadcore/build/cadcli: cgm.split.1 not checked"); return; }
    let ir = std::env::temp_dir().join(format!("cgm_split_{}.cgmir", std::process::id()));
    let _ = std::fs::remove_file(&ir);
    Command::new(&cadcli).arg("cgm").arg(&part).arg(&ir).output().unwrap();
    assert!(ir.exists(), "cadcli cgm wrote no IR");
    let m = Model::read(&std::fs::read(&ir).unwrap()).unwrap();
    let _ = std::fs::remove_file(&ir);
    let shells = displayed_shells(&m);
    let b = edge_bbox(&m, &shells);
    let diag = ((b[3] - b[0]).powi(2) + (b[4] - b[1]).powi(2) + (b[5] - b[2]).powi(2)).sqrt();
    let t = std::time::Instant::now();
    let tris = tessellate_with(&m, 1e-3 * diag, 1.0, &shells, 4).tris.len();
    assert!(tris < 6_000_000, "{tris} triangles");
    assert!(t.elapsed().as_secs() < 120, "{:?}", t.elapsed());
}
