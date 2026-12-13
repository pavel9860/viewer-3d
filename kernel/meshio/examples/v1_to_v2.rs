//! v1_to_v2 IN.mesh OUT.kin2: a local old display file (`.mesh` or KINS v1) as a KINS v2 file (the corpus kept in `web/meshes`).
#[path = "../tests/legacy_v1.rs"]
mod legacy_v1;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 { eprintln!("usage: v1_to_v2 IN.mesh OUT.kin2"); std::process::exit(2); }
    let s = legacy_v1::read(&std::fs::read(&a[1]).expect("cannot read the input")).expect("not a v1 file");
    let b = meshio::kins2::bytes(&s);
    std::fs::write(&a[2], &b).expect("cannot write the output");
    println!("{}: {} parts, {} instances, {} levels, {} triangles -> {} bytes", a[2], s.parts.len(), s.insts.len(), s.errs.len(), s.triangles(), b.len());
}
