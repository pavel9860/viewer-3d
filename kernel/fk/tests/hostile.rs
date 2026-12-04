//! Documents that parse but ask for impossible or extreme things: evaluation must answer with diagnostics, never
//! panic, hang or run out of memory. (`fuzz.rs` covers the front end only.)
use fk::eval::Memo;

/// run the document and require that every failure is reported as a diagnostic; returns whether it was ok
fn run(src: &str) -> bool {
    let r = fk::run(src, &mut Memo::new(), 2);
    matches!(r.report().get("ok"), Some(fk::report::Json::Bool(true)))
}

#[test]
fn degenerate_and_non_finite_sizes_are_errors_or_values() {
    for src in [
        "export box(-10, 20, 30)", "export box(0, 0, 0)", "export box(1e999, 1, 1)", "export box(1e300, 1e300, 1e300)",
        "export cylinder(r: 0, h: 0)", "export cylinder(r: -3, h: 5)", "export sphere(r: 0)", "export sphere(r: -1)",
        "export cone(r1: 0, r2: 0, h: 5)", "export cone(r1: 1, r2: 1, h: 0)", "export torus(big: 1, r: 2)", "export torus(big: 0, r: 0)",
        "export box(1, 1, 1) |> translate([1e999, 0, 0])", "export box(1, 1, 1) |> rotate([0, 0, 0], 1)",
        "export extrude(rect(1, 1), 0)", "export extrude(rect(0, 0), 1)", "export revolve(rect(1, 1), [0, 0, 0])",
        "export box(1, 1, 1) |> cut(box(1, 1, 1))", "export fillet(box(10, 10, 10), edges: select_edges(box(10, 10, 10)), r: 1000)",
        "export chamfer(box(10, 10, 10), edges: select_edges(box(10, 10, 10)), d: -1)", "export mesh(box(1, 1, 1), 0)", "export mesh(box(1, 1, 1), -1)",
        "export polygon([[0, 0], [0, 0], [0, 0]]) |> extrude(1)", "export polygon([[0, 0]]) |> extrude(1)", "export polygon([]) |> extrude(1)",
        "export path([0, 0]) |> close |> extrude(1)", "export path([0, 0]) |> arc_to([1, 0], [0.5, 0]) |> close |> extrude(1)",
        "export get([1, 2, 3], 7)", "export get([1, 2, 3], -1)", "export 1 / 0", "export sqrt(-1)", "export sin(1e999)",
    ] {
        run(src);
    }
}

#[test]
fn extreme_iteration_and_recursion_are_bounded() {
    run("export for i in 0..3000 -> box(1, 1, 1)");
    run("let a = for i in 0..100000000 -> i\nexport 1");
    run("fn f(a) = f(a + 1)\nexport f(0)");
    let nest = |n: usize| format!("export box({}1{}, 1, 1)", "(".repeat(n), ")".repeat(n));
    assert!(std::thread::Builder::new().stack_size(2 << 20).spawn(move || run(&nest(2000))).unwrap().join().is_ok());
    assert!(std::thread::Builder::new().stack_size(2 << 20).spawn(move || run(&nest(200_000))).unwrap().join().is_ok());
}
