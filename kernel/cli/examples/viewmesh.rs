//! viewmesh IN.stp OUT.kin2: `step::viewmesh::from_step` (compare with `brep mesh IN --out DIR`)
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (b, note) = step::viewmesh::from_step(&std::fs::read(&a[1]).unwrap(), 1e-3, brep::tess::Opts::default().edge_ratio, brep::par::WORKERS).unwrap();
    std::fs::write(&a[2], b).unwrap();
    println!("{note}");
}
