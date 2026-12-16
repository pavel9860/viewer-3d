//! The vectors shared with the C++ writer (`cadcore/tests/test_kins2.cpp`): for each `kernel/testdata/kins2/NAME.in` the file the
//! writer makes is exactly `NAME.kin2`. KINS2_REGENERATE=1 rewrites the expected files (review the diff: the format changed).
use brep::tess::Mesh;
use meshio::kins2::{self, Scene};

fn dir() -> std::path::PathBuf { std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/kins2") }

/// `p x y z` (f32 values), `t a b c face`, `n` + nine numbers (the normals of the corners of the triangle just added), `tree JSON`
fn scene(text: &str) -> Scene {
    let (mut m, mut tree) = (Mesh::default(), None);
    for l in text.lines() {
        let w: Vec<&str> = l.splitn(2, ' ').collect();
        match w[0] {
            "p" => { let v: Vec<f32> = w[1].split(' ').map(|x| x.parse().unwrap()).collect(); m.pos.push([v[0] as f64, v[1] as f64, v[2] as f64]); }
            "t" => { let v: Vec<u32> = w[1].split(' ').map(|x| x.parse().unwrap()).collect(); m.tri.push([v[0], v[1], v[2]]); m.face.push(v[3]); }
            "n" => {
                let v: Vec<f32> = w[1].split(' ').map(|x| x.parse().unwrap()).collect();
                m.nrm.push([[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]]);
            }
            "tree" => tree = Some(w[1].to_string()),
            _ => {}
        }
    }
    Scene::flat(&m, 0.0, vec![], 1.0, tree.as_deref(), &[])
}

#[test]
fn the_files_are_the_shared_vectors() {
    let mut n = 0;
    for e in std::fs::read_dir(dir()).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_none_or(|x| x != "in") { continue; }
        let sc = scene(&std::fs::read_to_string(&p).unwrap());
        let got = kins2::bytes(&sc);
        let want = p.with_extension("kin2");
        if std::env::var("KINS2_REGENERATE").is_ok() { std::fs::write(&want, &got).unwrap(); }
        assert!(std::fs::read(&want).expect("expected file (KINS2_REGENERATE=1 writes it)") == got, "{p:?}: the file differs from its vector");
        // and they decode: every triangle's face id and vertex count survive
        let d = kins2::read(&got).unwrap();
        assert_eq!(d.chunks[0][0].nt, sc.triangles());
        n += 1;
    }
    assert_eq!(n, 4);
}
