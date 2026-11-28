//! Language features: sketches, face selections, logic (lazy `if`), dimensions, and their report form.
use fk::eval::Memo;
use fk::graph::{Item, NodeOp};
use fk::ops::OPS;
use fk::value::Value;
use fk::{run, Run};
use std::f64::consts::PI;
use std::sync::Mutex;

/// Kernel work is serialized so the test harness never exceeds the thread budget.
static HEAVY: Mutex<()> = Mutex::new(());

fn go(src: &str) -> Run { let _g = HEAVY.lock().unwrap_or_else(|e| e.into_inner()); run(src, &mut Memo::new(), 2) }
fn arg_value(r: &Run, name: &str) -> Value {
    for it in &r.graph.items { if let Item::Let { name: n, arg, .. } = it { if n == name { return (*r.eval.arg(arg)).clone(); } } }
    panic!("no binding {name}");
}
fn num(r: &Run, name: &str) -> f64 { match arg_value(r, name) { Value::Num(x) => x, v => panic!("{name} is {v:?}: {:?}", r.diags) } }
fn failure(r: &Run, name: &str) -> String { match arg_value(r, name) { Value::Err(e) => format!("{}: {}", e.code, e.message), v => panic!("{name} did not fail: {v:?}") } }
fn compile_errors(src: &str) -> Vec<(String, String, String)> {
    fk::compile(src).1.into_iter().map(|d| (d.code.to_string(), d.message, d.hint.unwrap_or_default())).collect()
}
fn first_error(src: &str) -> (String, String, String) { compile_errors(src).into_iter().next().unwrap_or_else(|| panic!("no error for {src}")) }
fn close(a: f64, b: f64, tol: f64) { assert!((a - b).abs() <= tol, "{a} vs {b}"); }
fn count_op(r: &Run, name: &str) -> usize { r.graph.nodes.iter().filter(|n| matches!(n.op, NodeOp::Call(i) if OPS[i].name == name)).count() }

// ---- sketches -------------------------------------------------------------------------------------------------

#[test]
fn sketch_volumes_match_closed_forms() {
    let r = go("let slot = path([0, -2]) |> line_to([6, -2]) |> arc_to([6, 2], center: [6, 0]) |> line_to([0, 2]) |> arc_to([0, -2], center: [0, 0]) |> close()\n\
        let a = area(slot)\nlet v = volume(extrude(slot, h: 1))\n\
        let holed = volume(rect(8, 4) |> subtract([circle(1, at: [2, 0]), circle(0.5, at: [-2, 0])]) |> extrude(h: 2))\n\
        let tri = volume(polygon([[0, 0], [4, 0], [0, 3]]) |> extrude(h: 5))\n\
        let cyl = volume(circle(2) |> extrude(h: 3))\n\
        let cw = area(path([1, 0]) |> arc_to([-1, 0], center: [0, 0], dir: \"cw\") |> close())");
    assert!(r.diags.is_empty(), "{:?}", r.diags);
    close(num(&r, "a"), 24.0 + 4.0 * PI, 1e-12);
    close(num(&r, "v"), 24.0 + 4.0 * PI, 1e-3);
    close(num(&r, "holed"), (32.0 - PI * 1.25) * 2.0, 1e-3);
    close(num(&r, "tri"), 30.0, 1e-9);
    close(num(&r, "cyl"), PI * 4.0 * 3.0, 1e-3);
    close(num(&r, "cw"), PI / 2.0, 1e-12);
}

#[test]
fn sketch_placement_and_direction() {
    let r = go("let yz = polygon([[0, 0], [4, 0], [0, 3]], on: \"yz\", origin: [1, 0, 0]) |> extrude(h: 2)\nlet cx = get(center(yz), 0)\nlet zx = rect(2, 2, on: \"zx\", origin: [0, 5, 0]) |> extrude(h: 1)\nlet cy = get(center(zx), 1)\nlet slanted = volume(rect(2, 2) |> extrude(h: 2, dir: [1, 0, 1]))\nlet down = get(center(rect(2, 2) |> extrude(h: -4)), 2)");
    assert!(r.diags.is_empty(), "{:?}", r.diags);
    close(num(&r, "cx"), 2.0, 1e-9);
    close(num(&r, "cy"), 5.5, 1e-9);
    close(num(&r, "slanted"), 8.0 / 2f64.sqrt(), 1e-9);
    close(num(&r, "down"), -2.0, 1e-9);
}

#[test]
fn revolve_matches_pappus() {
    let r = go("let w = volume(rect(3, 4, at: [3.5, 2]) |> revolve(axis_dir: [0, 1, 0]))\n\
        let q = volume(rect(3, 4, at: [3.5, 2]) |> revolve(axis_dir: [0, 1, 0], angle: 90deg))\n\
        let c = volume(polygon([[0, 0], [3, 0], [0, 4]]) |> revolve(axis_dir: [0, 1, 0]))\n\
        let t = volume(circle(1, at: [3, 0]) |> revolve(axis_dir: [0, 1, 0]))\n\
        let m = volume(rect(3, 4, at: [13.5, 2]) |> revolve(axis_dir: [0, 1, 0], axis_origin: [10, 0, 0]))");
    assert!(r.diags.is_empty(), "{:?}", r.diags);
    for (n, want) in [("w", 84.0 * PI), ("q", 21.0 * PI), ("c", 12.0 * PI), ("t", 6.0 * PI * PI), ("m", 84.0 * PI)] { close(num(&r, n), want, 1e-3); }
}

#[test]
fn sketch_errors_explain_themselves() {
    let r = go("let open = path([0, 0]) |> line_to([1, 0])\nlet a = extrude(open, h: 1)\n\
        let bad_arc = path([1, 0]) |> arc_to([0, 2], center: [0, 0])\n\
        let twist = polygon([[0, 0], [2, 2], [2, 0], [0, 2]]) |> extrude(h: 1)\n\
        let outside = rect(2, 2) |> subtract(circle(1, at: [10, 0])) |> extrude(h: 1)\n\
        let other = rect(4, 4) |> subtract(circle(1, on: \"yz\"))\n\
        let cross = rect(2, 2, at: [0, 3]) |> revolve(axis_dir: [0, 1, 0], axis_origin: [0.5, 0, 0])\n\
        let plane = rect(1, 1, on: \"xz\")\n\
        let closed_twice = rect(1, 1) |> line_to([5, 5])\n\
        let few = polygon([[0, 0], [1, 1]])\n\
        let empty = path([0, 0]) |> close()\n\
        let zero = rect(1, 1) |> extrude(h: 0)\n\
        let dir = path([0, 0]) |> line_to([1, 0]) |> arc_to([0, 0], center: [0.5, 0], dir: \"up\")");
    let e = |n: &str| failure(&r, n);
    assert!(e("a").starts_with("E_SKETCH") && e("a").contains("still open"), "{}", e("a"));
    assert!(e("bad_arc").contains("on one circle") && e("bad_arc").contains("distance to the centre"), "{}", e("bad_arc"));
    assert!(e("twist").starts_with("E_MAKE") && e("twist").contains("intersects itself"), "{}", e("twist"));
    assert!(e("outside").starts_with("E_MAKE") && e("outside").contains("outside"), "{}", e("outside"));
    assert!(e("other").starts_with("E_SKETCH") && e("other").contains("same `on` and `origin`"), "{}", e("other"));
    assert!(e("cross").starts_with("E_MAKE") && e("cross").contains("crosses the axis"), "{}", e("cross"));
    assert!(e("plane").contains("written \"zx\""), "{}", e("plane"));
    assert!(e("closed_twice").contains("already closed"), "{}", e("closed_twice"));
    assert!(e("few").contains("at least 3 points"), "{}", e("few"));
    assert!(e("empty").contains("no segments"), "{}", e("empty"));
    assert!(e("zero").starts_with("E_PARAM"), "{}", e("zero"));
    assert!(e("dir").contains("\"ccw\" or \"cw\""), "{}", e("dir"));
    // kinds: a sketch is not a solid, a solid is not a sketch
    assert!(first_error("let a = volume(rect(1, 1))").1.contains("expected solid, got sketch"));
    assert!(first_error("let a = extrude(box(1, 1, 1), h: 1)").1.contains("expected sketch, got solid"));
    assert!(first_error("let a = polygon([1, 2, 3])").1.contains("list of 2D points"));
}

// ---- face selections ------------------------------------------------------------------------------------------

#[test]
fn face_selections_and_their_edges() {
    let r = go("let p = box(4, 4, 2) |> cut(cylinder(r: 1, h: 4))\n\
        let top = select_faces(p, surface: \"plane\", normal: [0, 0, 1])\n\
        let planes = count(select_faces(p, surface: \"plane\"))\n\
        let cyls = count(select_faces(p, surface: \"cylinder\"))\n\
        let all = count(select_faces(p))\n\
        let n_top = count(top)\nlet e_top = count(edges_of(top))\n\
        let e_all = count(edges_of(select_faces(p)))\n\
        let near = nearest_face(p, to: [1.5, 0, 3])\nlet e_near = count(edges_of(near))\n\
        let side = count(edges_of(nearest_face(p, to: [5, 0, 0])))\n\
        let soft = fillet(p, edges: edges_of(top), r: 0.1)\nlet made = count(select_faces(soft, created_by: \"fillet\"))\nlet tori = count(select_faces(soft, created_by: \"fillet\", surface: \"torus\"))");
    assert!(r.diags.is_empty(), "{:?}", r.diags);
    let want = [("planes", 6.0), ("cyls", 1.0), ("all", 7.0), ("n_top", 1.0), ("e_top", 5.0), ("e_all", 15.0), ("e_near", 5.0), ("side", 4.0), ("made", 5.0), ("tori", 1.0)];
    for (n, w) in want { assert_eq!(num(&r, n), w, "{n}"); }
}

#[test]
fn face_selection_errors_list_what_the_solid_has() {
    let r = go("let a = box(2, 2, 2)\nlet b = box(3, 3, 3)\n\
        let none = select_faces(a, surface: \"sphere\")\nlet bad = select_faces(a, surface: \"disc\")\nlet by = select_faces(a, created_by: \"fillet\")\n\
        let tilt = select_faces(a, normal: [1, 1, 0])\n\
        let foreign = fillet(b, edges: edges_of(select_faces(a)), r: 0.1)\n\
        let tie = nearest_face(a, to: [0, 0, 0])");
    let e = |n: &str| failure(&r, n);
    assert!(e("none").contains("the solid has 6 faces: base 6, boolean 0, fillet 0, chamfer 0; plane 6, cylinder 0"), "{}", e("none"));
    assert!(e("bad").contains("`surface` must be one of"), "{}", e("bad"));
    assert!(e("by").starts_with("E_SELECT"));
    assert!(e("tilt").starts_with("E_SELECT"), "a normal matches planar faces whose outward normal is exactly that");
    assert!(e("foreign").contains("taken from another solid"), "{}", e("foreign"));
    assert!(e("tie").contains("ambiguous"), "{}", e("tie"));
    assert!(first_error("let a = count(box(1, 1, 1))").1.contains("expected edges or faces, got solid"));
    assert!(first_error("let a = fillet(box(1, 1, 1), edges: select_faces(box(1, 1, 1)), r: 0.1)").1.contains("expected edges, got faces"));
}

// ---- logic ----------------------------------------------------------------------------------------------------

#[test]
fn constant_conditions_fold_and_the_other_branch_leaves_no_node() {
    let src = "let n = 3\nlet a = if n > 2 then box(2, 2, 2) else cylinder(r: 1, h: 1)\nlet w = if n > 5 then 1 / 0 else 7\nlet t = n > 1 and n < 5 or 1 / 0 > 1\nlet f = not (n == 3)\nlet g = n == 4 and 1 / 0 > 1";
    let r = go(src);
    assert!(r.diags.is_empty(), "{:?}", r.diags);
    assert_eq!((num(&r, "w"), r.eval.skipped), (7.0, 0));
    assert!(matches!(arg_value(&r, "t"), Value::Bool(true)) && matches!(arg_value(&r, "f"), Value::Bool(false)) && matches!(arg_value(&r, "g"), Value::Bool(false)));
    assert_eq!(count_op(&r, "cylinder"), 0, "the unchosen branch is not in the graph");
    assert_eq!(count_op(&r, "box"), 1);
    assert!(!r.graph.nodes.iter().any(|n| matches!(n.op, NodeOp::If)), "constant conditions fold at lowering");
}

#[test]
fn runtime_conditions_evaluate_only_the_chosen_branch() {
    let src = "let big = box(10, 10, 10)\n\
        let v = if volume(big) > 500 then box(1, 1, 1) else cylinder(r: -1, h: 1)\n\
        let u = if volume(big) < 500 then cylinder(r: -1, h: 1) else box(2, 1, 1)\n\
        let nested = if volume(big) > 500 then (if volume(big) > 5000 then cylinder(r: -2, h: 1) else box(3, 1, 1)) else cylinder(r: -3, h: 1)\n\
        let both = volume(v) + volume(u) + volume(nested)";
    let r = go(src);
    assert!(r.diags.is_empty(), "{:?}", r.diags);
    assert!(r.report().render(false).contains("\"ok\":true"), "a branch that is not taken is not an error: {}", r.report().render(false));
    close(num(&r, "both"), 1.0 + 2.0 + 3.0, 1e-9);
    assert_eq!(count_op(&r, "cylinder"), 4, "all branches are in the graph ...");
    assert_eq!(r.eval.skipped, 4, "... but the four cylinders are never computed");
    assert_eq!(r.eval.computed + r.eval.skipped, r.graph.nodes.len());
    // a branch that is taken and fails is a real error
    let bad = go("let big = box(10, 10, 10)\nlet v = if volume(big) > 500 then cylinder(r: -1, h: 1) else box(1, 1, 1)\nlet w = volume(v)");
    assert!(failure(&bad, "w").contains("failed computation") && bad.report().render(false).contains("\"code\":\"E_PARAM\""), "the root cause is reported once");
    // the same node outside a branch is always computed
    let shared = go("let big = box(10, 10, 10)\nlet c = cylinder(r: 1, h: 1)\nlet v = if volume(big) > 500 then box(1, 1, 1) else cylinder(r: 1, h: 1)\nlet z = volume(c)");
    assert_eq!(shared.eval.skipped, 1);
    close(num(&shared, "z"), PI, 1e-3);
}

#[test]
fn branches_are_checked_even_when_not_taken() {
    assert!(first_error("let a = if true then 1 else box(1, 1, 1)").1.contains("the branches of `if` differ"));
    assert!(first_error("let a = if false then box(1, 1, 1, 2) else 1").1.contains("by keyword"));
    assert_eq!(first_error("let a = if true then 1mm else 2deg").0, "E_UNIT");
    assert!(first_error("let a = if 1 then 1 else 2").1.contains("a condition must be a bool"));
    assert!(first_error("let a = not 1").1.contains("a condition must be a bool"));
    assert!(first_error("let a = 1 and true").1.contains("a condition must be a bool"));
    let chain = first_error("let a = 1 < 2 < 3");
    assert!(chain.1.contains("do not chain") && chain.2.contains("a < b and b < c"), "{chain:?}");
    assert!(first_error("let a = if true then 1").1.contains("expected `else`"));
}

// ---- dimensions -----------------------------------------------------------------------------------------------

#[test]
fn dimensions_are_checked_at_lowering() {
    let (code, msg, hint) = first_error("let a = 5mm + 90deg");
    assert_eq!(code, "E_UNIT");
    assert!(msg.contains("cannot add length (mm) and angle (rad)") && hint.contains("write 90deg"), "{msg} / {hint}");
    let (_, m, h) = first_error("let a = box(1, 1, 1)\nlet b = rotate(a, axis: [0, 0, 1], angle: 90)");
    assert!(m.contains("90 radians") && m.contains("write 90deg"), "{m}");
    assert!(h.contains("lengths: mm"), "{h}");
    assert!(first_error("let a = box(volume(box(1, 1, 1)), 1, 1)").1.contains("expected length (mm), got volume (mm\u{b3})"));
    assert!(first_error("let a = box(1, 1, 1)\nlet b = volume(a) + area(a)").1.contains("cannot add volume (mm\u{b3}) and area (mm\u{b2})"));
    assert!(first_error("let a = 1mm < 1deg").1.contains("cannot compare"));
    assert!(first_error("let a = sqrt(5mm)").1.contains("no whole unit"));
    assert!(first_error("assert 5mm ~ 90deg ± 1").1.contains("different dimensions"));
    assert!(first_error("let a = [1mm, 2deg]").1.contains("list elements differ"));
    assert!(first_error("let a = sin(5mm)").1.contains("expected angle (rad), got length (mm)"));
    // what is allowed: plain numbers adopt the dimension; radians and computed angles pass; dimensions multiply out
    let ok = go("let a = box(10, 10, 10)\nlet r1 = rotate(a, axis: [0, 0, 1], angle: pi / 2)\nlet r = rotate(a, axis: [0, 0, 1], angle: 90deg)\nlet r3 = rotate(a, axis: [0, 0, 1], angle: 6)\n\
        let h = volume(a) / area(rect(10, 10))\nlet s = sqrt(volume(a) / 10mm)\nlet l = 5mm + 3\nlet z = box(l, 1cm, 0.4in)\nassert 1000 ~ volume(a) ± 1e-9\nassert h > 9mm");
    assert!(ok.diags.is_empty(), "{:?}", ok.diags);
    close(num(&ok, "h"), 10.0, 1e-9);
    close(num(&ok, "s"), 10.0, 1e-9);
}

#[test]
fn unit_is_reported_for_numbers() {
    let r = go("let a = box(2, 3, 4)\nlet v = volume(a)\nlet n = faces(a)\nlet turn = 90deg\nlet l = 2cm");
    let rep = r.report().render(false);
    for (name, unit) in [("v", "volume (mm\u{b3})"), ("turn", "angle (rad)"), ("l", "length (mm)")] {
        assert!(rep.contains(&format!("\"name\":\"{name}\",\"kind\":\"number\",\"unit\":\"{unit}\"")), "{name}: {rep}");
    }
    assert!(rep.contains("\"name\":\"n\",\"kind\":\"number\",\"span\""), "a plain number has no unit field: {rep}");
}

// ---- report ---------------------------------------------------------------------------------------------------

#[test]
fn new_values_are_reported_compactly() {
    let r = go("let s = rect(4, 2) |> subtract(circle(0.5))\nlet o = path([0, 0]) |> line_to([1, 0])\nlet f = select_faces(box(1, 1, 1), normal: [0, 0, 1])\nlet e = edges_of(f)");
    let rep = r.report().render(false);
    assert!(rep.contains("\"name\":\"s\",\"kind\":\"sketch\"") && rep.contains("\"metrics\":{\"loops\":2,\"segments\":5,\"closed\":true,\"area\":"), "{rep}");
    assert!(rep.contains("\"normal\":[0,0,1]"), "{rep}");
    assert!(rep.contains("\"loops\":1,\"segments\":1,\"closed\":false,\"normal\""), "an open path has no area: {rep}");
    assert!(rep.contains("\"kind\":\"faces\"") && rep.contains("\"value\":{\"faces\":1}"), "{rep}");
    assert!(rep.contains("\"kind\":\"edges\"") && rep.contains("\"value\":{\"edges\":4}"), "{rep}");
}

#[test]
fn new_values_hash_deterministically() {
    let src = "let s = path([0, 0]) |> line_to([3, 0]) |> arc_to([3, 2], center: [3, 1]) |> close()\nlet b = box(2, 2, 2)\nlet f = select_faces(b, normal: [0, 0, 1])\nlet e = edges_of(f)\nlet x = extrude(s, h: 1)\nlet y = if volume(x) > 1 then b else x";
    let (a, b) = (go(src), { let _g = HEAVY.lock().unwrap_or_else(|e| e.into_inner()); run(src, &mut Memo::new(), 1) });
    assert!(a.diags.is_empty(), "{:?}", a.diags);
    assert_eq!(a.hashes(), b.hashes());
    let other = go(&src.replace("[3, 2]", "[3, 2.5]").replace("center: [3, 1]", "center: [3, 1.25]"));
    assert_ne!(a.hashes()[0], other.hashes()[0], "the sketch digest sees its coordinates");
}
