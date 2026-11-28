//! Every document in examples/*.fk must compile, evaluate without errors, and pass its own asserts.
use fk::eval::Memo;
use fk::report::Json;

#[test]
fn all_examples_pass() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples");
    let mut files: Vec<_> = std::fs::read_dir(dir).expect("examples dir").filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "fk")).collect();
    files.sort();
    assert!(files.len() >= 10, "need at least 10 example documents, found {}", files.len());
    for f in &files {
        let src = std::fs::read_to_string(f).expect("read example");
        let r = fk::run(&src, &mut Memo::new(), 4);
        let rep = r.report();
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        assert!(matches!(rep.get("ok"), Some(Json::Bool(true))), "{name}: {}", rep.get("diagnostics").map(|d| d.render(true)).unwrap_or_default());
        assert!(matches!(rep.get("asserts"), Some(Json::Arr(a)) if !a.is_empty()), "{name}: no asserts");
    }
}

#[test]
fn examples_check_without_evaluation() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples");
    for e in std::fs::read_dir(dir).expect("examples dir").filter_map(|e| e.ok()) {
        let src = std::fs::read_to_string(e.path()).expect("read");
        let (_, d, _) = fk::compile(&src);
        assert!(d.is_empty(), "{:?}: {d:?}", e.path());
    }
}
