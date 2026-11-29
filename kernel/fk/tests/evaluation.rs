//! End-to-end evaluation: closed-form volumes, assert reporting, error poisoning, memo reuse, determinism.
use fk::eval::Memo;
use fk::graph::Item;
use fk::report::Json;
use fk::value::Value;
use fk::{run, Run};
use std::collections::HashSet;
use std::f64::consts::PI;
use std::sync::Mutex;

/// Heavy kernel work is serialized so the test harness never exceeds the 4-thread budget.
static HEAVY: Mutex<()> = Mutex::new(());

fn num(r: &Run, name: &str) -> f64 {
    for it in &r.graph.items {
        if let Item::Let { name: n, arg, .. } = it { if n == name { if let Value::Num(x) = &*r.eval.arg(arg) { return *x; } } }
    }
    panic!("no numeric binding {name}: {:?}", r.diags);
}
fn keys(r: &Run) -> HashSet<u128> { r.graph.nodes.iter().map(|n| n.key).collect() }
fn field<'a>(j: &'a Json, k: &str) -> &'a Json { j.get(k).unwrap_or_else(|| panic!("missing {k}")) }
fn arr(j: &Json) -> &Vec<Json> { if let Json::Arr(a) = j { a } else { panic!("not an array") } }

#[test]
fn box_minus_cylinder_matches_closed_form() {
    let _g = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
    let r = run("let v = volume(cut(box(20, 20, 20), cylinder(r: 4, h: 30)))", &mut Memo::new(), 4);
    assert!(r.diags.is_empty(), "{:?}", r.diags);
    let want = 8000.0 - PI * 16.0 * 20.0;
    assert!((num(&r, "v") - want).abs() / want < 1e-6, "{} vs {want}", num(&r, "v"));
}

/// The exact `volume` of a plate with 16 holes takes minutes in brep (adaptive quadrature to 1e-12 on every cylinder
/// triangle), so the volume check goes through the tessellation. Hole walls are exact circles meshed to the chord, so
/// the mesh volume may differ from the exact one by at most the curved area times the chord (hole walls: 16·2π·2·5).
#[test]
fn plate_with_4x4_holes_via_comprehension() {
    let _g = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
    let src = "let holes = for i in 0..4, j in 0..4 -> cylinder(r: 2, h: 10, at: [-37.5 + 25 * i, -37.5 + 25 * j, 0])\nlet f = faces(box(100, 100, 5) |> cut(holes))\nlet m = mesh(box(100, 100, 5) |> cut(holes), chord: 0.01)\nlet v = mesh_volume(m)\nlet ok = closed(m)";
    let r = run(src, &mut Memo::new(), 4);
    let want = 100.0 * 100.0 * 5.0 - 16.0 * PI * 4.0 * 5.0;
    assert!(r.diags.is_empty(), "{:?}", r.diags);
    assert!((num(&r, "v") - want).abs() <= 16.0 * 2.0 * PI * 2.0 * 5.0 * 0.01, "{} vs {want}", num(&r, "v"));
    assert_eq!(num(&r, "f"), 22.0);
}

#[test]
fn assert_pass_and_fail_are_reported_with_spans() {
    let src = "let a = box(2, 3, 4)\nassert volume(a) ~ 24 ± 1e-9\nassert volume(a) ~ 25 ± 0.5\nassert faces(a) == 7\nassert 1 < 2\n";
    let r = run(src, &mut Memo::new(), 2);
    let rep = r.report();
    assert!(matches!(field(&rep, "ok"), Json::Bool(false)));
    let passes: Vec<bool> = arr(field(&rep, "asserts")).iter().map(|a| matches!(field(a, "pass"), Json::Bool(true))).collect();
    assert_eq!(passes, vec![true, false, false, true]);
    let diags = arr(field(&rep, "diagnostics"));
    assert_eq!(diags.len(), 2);
    assert_eq!(field(&diags[0], "code").render(false), "\"E_ASSERT\"");
    assert_eq!(field(&diags[0], "span").render(false), "\"3:1\u{2013}3:28\"");
    assert_eq!(field(&diags[1], "source").render(false), "\"assert faces(a) == 7\"");
    let failed = &arr(field(&rep, "asserts"))[1];
    let f = |k: &str| field(failed, k).render(false).parse::<f64>().unwrap_or(f64::NAN);
    assert!((f("actual") - 24.0).abs() < 1e-9 && (f("delta") + 1.0).abs() < 1e-9 && f("expected") == 25.0 && f("tol") == 0.5);
}

#[test]
fn errors_are_values_and_poison_only_dependants() {
    let src = "let bad = cylinder(r: -1, h: 2)\nlet c = cut(box(1, 1, 1), bad)\nlet v = volume(c)\nlet ok = volume(box(2, 2, 2))\n";
    let r = run(src, &mut Memo::new(), 4);
    assert!((num(&r, "ok") - 8.0).abs() < 1e-9);
    let rep = r.report();
    let diags = arr(field(&rep, "diagnostics"));
    assert_eq!(diags.len(), 1, "only the root cause is reported: {}", rep.render(false));
    assert_eq!(field(&diags[0], "code").render(false), "\"E_PARAM\"");
    let b = arr(field(&rep, "bindings"));
    assert_eq!(field(field(&b[1], "error"), "poisoned").render(false), "true");
    assert_eq!(field(field(&b[0], "error"), "poisoned").render(false), "false");
}

#[test]
fn diagnostics_carry_hints() {
    let (_, d, _) = fk::compile("let plate = box(1, 2, 3)\nexport volume(plat)\nlet c = cylinder(rad: 1, h: 2)\nlet x = box(1, 2)\nlet y = cut(1, 2)\nlet z = bax(1, 2, 3)\nlet w = box(1, 2, 3, 4)");
    let hint = |code: &str| d.iter().find(|x| x.code == code).and_then(|x| x.hint.clone()).unwrap_or_else(|| panic!("no {code}: {d:?}"));
    assert!(hint("E_NAME").contains("plate"), "{}", hint("E_NAME"));
    assert!(hint("E_KEYWORD").contains("did you mean `r`") && hint("E_KEYWORD").contains("valid keywords: r, h, at, axis"));
    assert!(d.iter().any(|x| x.code == "E_MISSING" && x.hint.as_deref().is_some_and(|h| h.contains("box(x: length (mm)"))));
    assert!(d.iter().any(|x| x.code == "E_TYPE" && x.message.contains("expected solid, got number")));
    assert!(d.iter().any(|x| x.code == "E_NAME" && x.hint.as_deref().is_some_and(|h| h.contains("box"))));
    assert!(d.iter().any(|x| x.code == "E_ARGS" && x.message.contains("by keyword")));
    // one line per problem, none reported twice
    assert_eq!(d.len(), 8, "{d:?}");
}

#[test]
fn edit_recomputes_only_dependants() {
    let _g = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
    let doc = |w: &str| format!("let w = {w}\nlet a = box(w, 10, 10)\nlet c = cut(a, cylinder(r: 2, h: 30))\nlet v = volume(c)\nlet b = box(5, 5, 5)\nlet u = volume(b)\n");
    let mut memo = Memo::new();
    let r1 = run(&doc("20"), &mut memo, 4);
    assert_eq!((r1.eval.computed, r1.eval.reused), (r1.graph.nodes.len(), 0));
    let r2 = run(&doc("20"), &mut memo, 4);
    assert_eq!((r2.eval.computed, r2.eval.reused), (0, r2.graph.nodes.len()));
    assert_eq!(r1.hashes(), r2.hashes());
    let r3 = run(&doc("22"), &mut memo, 4);
    let k1 = keys(&r1);
    let changed = r3.graph.nodes.iter().filter(|n| !k1.contains(&n.key)).count();
    assert!(changed > 0 && changed < r3.graph.nodes.len());
    assert_eq!(r3.eval.computed, changed);
    assert_eq!(r3.eval.reused, r3.graph.nodes.len() - changed);
    // volume(b) and the box b are untouched by the edit
    assert!((num(&r3, "u") - 125.0).abs() < 1e-9);
    assert!((num(&r3, "v") - (22.0 * 100.0 - PI * 4.0 * 10.0)).abs() < 0.01);
    // editing back finds the old entries again
    assert_eq!(run(&doc("20"), &mut memo, 4).eval.computed, 0);
}

#[test]
fn identical_documents_and_worker_counts_give_identical_hashes() {
    let _g = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
    let src = "let a = cut(box(20, 20, 20), cylinder(r: 4, h: 30))\nlet b = union(box(10, 10, 10), box(10, 10, 10, at: [5, 3, 2]))\nlet c = intersect(box(10, 10, 10), box(10, 10, 10, at: [5, 3, 2]))\nlet m = mesh(cylinder(r: 3, h: 4), chord: 0.05)\nexport a\nexport b\nexport c\nexport m";
    let h1 = run(src, &mut Memo::new(), 1);
    let h4 = run(src, &mut Memo::new(), 4);
    let h4b = run(src, &mut Memo::new(), 4);
    assert!(h1.diags.is_empty() && h1.hashes().len() == 8);
    assert_eq!(h1.hashes(), h4.hashes());
    assert_eq!(h4.hashes(), h4b.hashes());
    let k = |r: &Run| r.graph.nodes.iter().map(|n| n.key).collect::<Vec<_>>();
    assert_eq!(k(&h1), k(&h4));
}

#[test]
fn identical_subexpressions_share_one_node() {
    let (g, d, _) = fk::compile("let a = box(1, 2, 3)\nlet b = box(1, 2, 3, at: [0, 0, 0])\nlet c = box(1, 2, 3, at: [0, 0, 1])\nlet v = volume(a)\nlet w = volume(b)");
    assert!(d.is_empty());
    // boxes a == b (default at), c differs; volume(a) == volume(b); metrics probes are shared with `volume(..)`
    let boxes = g.nodes.iter().filter(|n| n.kind == fk::value::Kind::Solid).count();
    assert_eq!(boxes, 2);
    let vols = g.nodes.iter().filter(|n| matches!(n.op, fk::graph::NodeOp::Call(i) if fk::ops::OPS[i].name == "volume")).count();
    assert_eq!(vols, 2);
}

#[test]
fn json_is_escaped_and_well_formed() {
    let j = Json::obj(vec![("a\"b", Json::str("l1\nl2\t\u{1}")), ("n", Json::Num(f64::NAN)), ("v", Json::Arr(vec![Json::Num(1.5), Json::Bool(true), Json::Null]))]);
    assert_eq!(j.render(false), "{\"a\\\"b\":\"l1\\nl2\\t\\u0001\",\"n\":null,\"v\":[1.5,true,null]}");
    assert!(j.render(true).contains("\n  \"v\": [1.5, true, null]"));
}

/// Selections fail loudly: an empty filter lists what the solid has; a selection of one solid cannot blend another.
#[test]
fn edge_selection_errors_explain_themselves() {
    let src = "let a = box(2, 2, 2)\nlet none = select_edges(a, created_by: \"fillet\")\nlet b = box(3, 3, 3) |> fillet(edges: select_edges(a), r: 0.1)\nlet c = select_edges(a, curve: \"spline\")\nlet n = count(nearest_edge(a, to: [1, 1, 0]))";
    let r = run(src, &mut Memo::new(), 1);
    let rep = r.report().render(false);
    assert!(rep.contains("no edge matches; the solid has 12 edges: base 12"), "{rep}");
    assert!(rep.contains("taken from another solid"), "{rep}");
    assert!(rep.contains("`curve` must be one of"), "{rep}");
    assert_eq!(num(&r, "n"), 1.0);
}

/// `import` depends on the file's content, not only its path: an unchanged file is reused, an edited one is read again.
#[test]
fn import_is_keyed_by_file_content() {
    let path = std::env::temp_dir().join(format!("fk_import_key_{}.stp", std::process::id()));
    let src = format!("let s = import(\"{}\")", path.display());
    let mut memo = Memo::new();
    std::fs::write(&path, "not a STEP file").unwrap();
    let first = run(&src, &mut memo, 1);
    assert!(first.report().render(false).contains("E_IMPORT"));
    let again = run(&src, &mut memo, 1);
    assert_eq!(again.eval.computed, 0, "unchanged file: everything reused");
    std::fs::write(&path, "still not a STEP file").unwrap();
    let edited = run(&src, &mut memo, 1);
    assert!(edited.eval.computed > 0, "edited file: read again");
    std::fs::remove_file(&path).unwrap();
}

/// Provenance survives later operations: a hole's rim split by a second cut is still "created by a boolean", and
/// fillet faces' edges stay "created by fillet" after a cut through them.
#[test]
fn selections_by_origin_survive_later_operations() {
    let src = "let plate = box(4, 4, 1) |> cut(cylinder(r: 0.5, h: 2))\n\
let rims0 = count(select_edges(plate, created_by: \"boolean\", normal: [0, 0, 1]))\n\
let slotted = plate |> cut(box(0.2, 3, 2))\n\
let rims1 = count(select_edges(slotted, created_by: \"boolean\", curve: \"circle\", normal: [0, 0, 1]))\n\
let base1 = count(select_edges(slotted, created_by: \"base\"))\n\
let round = box(2, 2, 2) |> fillet(edges: nearest_edge(box(2, 2, 2), to: [1, 1, 0]), r: 0.2)\n\
let fil0 = count(select_edges(round, created_by: \"fillet\"))\n\
let cut_round = round |> cut(box(4, 4, 1, at: [0, 0, 1]))\n\
let fil1 = count(select_edges(cut_round, created_by: \"fillet\"))";
    let r = run(src, &mut Memo::new(), 1);
    assert!(r.diags.is_empty(), "{:?}", r.diags);
    assert_eq!(num(&r, "rims0"), 1.0);
    // the slot (x in ±0.1) crosses the top rim circle at 4 points: two arcs stay, the right one also split at the
    // circle's own seam vertex (angle 0); all three pieces are still born in the first cut
    assert_eq!(num(&r, "rims1"), 3.0, "{}", r.report().render(false));
    assert!(num(&r, "base1") > 0.0);
    assert!(num(&r, "fil0") > 0.0 && num(&r, "fil1") > 0.0, "{}", r.report().render(false));
}

/// `direction` keeps straight edges parallel to a vector (either sense): a box has 4 along each axis, a cylinder only its seam.
#[test]
fn edges_by_direction() {
    let src = "let b = box(4, 3, 2)\nlet z = count(select_edges(b, direction: [0, 0, -1]))\nlet x = count(select_edges(b, direction: [2, 0, 0]))\nlet d = count(select_edges(b, direction: [1, 1, 0]))\nlet c = count(select_edges(cylinder(r: 1, h: 2), direction: [0, 0, 1]))";
    let r = run(src, &mut Memo::new(), 1);
    assert_eq!((num(&r, "z"), num(&r, "x"), num(&r, "c")), (4.0, 4.0, 1.0));
    assert!(r.report().render(false).contains("no edge matches"), "a diagonal direction matches nothing");
}

/// A failure is reported once, at its root: asserts that depend on it are marked blocked, not reported again.
#[test]
fn dependent_asserts_are_blocked_not_reported() {
    let src = "let s = box(2, 2, 2) |> fillet(edges: select_edges(box(2, 2, 2), created_by: \"fillet\"), r: 0.1)\nassert valid(s)\nassert volume(s) ~ 8 ± 1";
    let rep = run(src, &mut Memo::new(), 1).report();
    let Some(Json::Arr(d)) = rep.get("diagnostics") else { panic!() };
    assert_eq!(d.len(), 1, "{}", rep.render(false));
    assert!(rep.render(false).contains("\"blocked\":true"));
}

fn solid(r: &Run, name: &str) -> std::sync::Arc<brep::topo::Body> {
    let i = r.graph.items.iter().find_map(|it| match it { Item::Let { name: n, arg, .. } if n == name => Some(arg), _ => None }).unwrap();
    match &*r.eval.arg(i) { Value::Solid(b) => b.clone(), _ => panic!("{name} is not a solid") }
}

/// `describe` states features by meaning: a through hole opens into faces at both ends, a blind one has a floor,
/// corner fillets are partial convex cylinders, planes carry their extent; `section` gives exact contours.
#[test]
fn describe_and_section_state_features_exactly() {
    let src = "let p = box(80, 50, 6) |> fillet(edges: select_edges(box(80, 50, 6), direction: [0, 0, 1]), r: 5) |> cut(cylinder(r: 3, h: 10, at: [32, 17, 0])) |> cut(cylinder(r: 2, h: 4, at: [-32, 17, 3]))";
    let r = run(src, &mut Memo::new(), 1);
    let p = solid(&r, "p");
    let d = fk::describe::describe(&p).unwrap_or_else(|e| panic!("{}", e.message));
    assert!(d.contains("hole: diameter 6, axis +z, at (x, y) = (32, 17), z -3 .. 3, length 6; end -3: opens into plane; end 3: opens into plane"), "{d}");
    assert!(d.contains("hole: diameter 4, axis +z, at (x, y) = (-32, 17), z 1 .. 3, length 2; end 1: closed by a floor: plane; end 3: opens into plane"), "{d}");
    // the 4 corner fillets are one pattern line: a 2 x 2 grid of the same feature
    assert!(d.contains("4 x [convex cylinder (outside fillet or rounded edge): diameter 10") && d.contains("grid: x: 2 at spacing 70 from -35; y: 2 at spacing 40 from -20"), "{d}");
    assert!(d.contains("sweeps 90°"), "{d}");
    assert!(d.contains("plane, outward -y, at y = -25, spans x -35 .. 35, z -3 .. 3: area 420"), "{d}");
    let s = fk::describe::section(&p, 2, 0.0, 1).unwrap_or_else(|e| panic!("{}", e.message));
    assert!(s.contains("arc centre (-35, -20, 0) radius 5"), "{s}");
    assert!(s.contains("circle centre (32, 17, 0) radius 3"), "{s}");
    assert!(!s.contains("radius 2"), "the blind hole does not reach z = 0: {s}");
    assert!(fk::describe::section(&p, 2, 9.0, 1).is_err(), "a plane that misses the solid is an error");
}

/// `at` is the centre of every primitive, cones included: a cone with `at` z = 10 and h = 10 spans z 5 .. 15.
#[test]
fn cone_at_is_the_centre() {
    let r = run("let c = cone(r1: 4, r2: 2, h: 10, at: [0, 0, 10])\nlet lo = get(center(c), 2) - get(size(c), 2) / 2\nlet x = cone(r1: 4, r2: 2, h: 6, axis: \"x\")\nlet xl = get(center(x), 0) - get(size(x), 0) / 2", &mut Memo::new(), 1);
    assert_eq!((num(&r, "lo"), num(&r, "xl")), (5.0, -3.0));
}

/// A cone revolved through 120 degrees meshes closed with a bounded triangle count (refinement used to run away on
/// such sectors).
#[test]
fn revolved_cone_sector_meshes_without_runaway() {
    let r = run("let c = polygon([[0, 0], [0, 10], [20, 0]], on: \"zx\") |> revolve(axis_dir: [0, 0, 1], angle: 120deg)\nlet ok = closed(mesh(c, chord: 0.001))\nlet k = if ok then 1 else 0\nlet n = triangles(mesh(c, chord: 0.001))", &mut Memo::new(), 1);
    assert_eq!(num(&r, "k"), 1.0, "mesh closed");
    assert!(num(&r, "n") < 5000.0, "{} triangles", num(&r, "n"));
}

/// Cross holes, from a real part (a lathe head: 6 pockets around the axis, 3 radial holes crossing at the centre):
/// one multi-tool cut equals the cuts one after another, the solid is valid and meshes closed, a hole crossing the
/// seam and one away from it give the same volume, and three holes meeting at one point work away from the origin.
#[test]
fn cross_holes_crossing_pockets_and_each_other() {
    let src = "let pockets = for k in 0..6 -> cylinder(r: 3, h: 20, at: [11 * cos(k * 60deg), 11 * sin(k * 60deg), 10])
let r0 = cylinder(r: 2, h: 34, at: [0, 0, 20], axis: \"x\")
let r60 = r0 |> rotate(axis: [0, 0, 1], angle: 60deg)
let r120 = r0 |> rotate(axis: [0, 0, 1], angle: 120deg)
let base = cylinder(r: 15, h: 44, at: [0, 0, 22]) |> cut(pockets)
let once = base |> cut([r0, r60, r120])
let steps = base |> cut(r0) |> cut(r60) |> cut(r120)
let ok = valid(once) and valid(steps) and closed(mesh(once))
let k = if ok then 1 else 0
let d = abs(volume(once) - volume(steps))
let hx = volume(cylinder(r: 15, h: 10) |> cut(cylinder(r: 2, h: 34, axis: \"x\")))
let hy = volume(cylinder(r: 15, h: 10) |> cut(cylinder(r: 2, h: 34, axis: \"y\")))
let tri = cylinder(r: 15, h: 10, at: [0, 0, 20]) |> cut([r0, r60, r120])
let kt = if valid(tri) then 1 else 0";
    let r = run(src, &mut Memo::new(), 4);
    assert_eq!((num(&r, "k"), num(&r, "kt")), (1.0, 1.0), "{}", r.report().render(false));
    assert!(num(&r, "d") < 1e-6 * 16000.0, "one cut vs steps differ by {}", num(&r, "d"));
    assert!((num(&r, "hx") - num(&r, "hy")).abs() < 1e-8 * num(&r, "hx"), "x {} y {}", num(&r, "hx"), num(&r, "hy"));
}
