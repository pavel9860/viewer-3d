//! The front end must never panic or hang, whatever the input: random bytes and random token sequences, fixed seed.
use kcore::Rng;

const TOKENS: &[&str] = &[
    "let", "fn", "assert", "export", "for", "in", "true", "false", "box", "cylinder", "cut", "volume", "x", "y", "n", "pi", "(", ")", "[", "]", ",", ":", "=", "|>", "..", "->",
    "+", "-", "*", "/", "<", "<=", ">", ">=", "==", "!=", "~", "\u{b1}", "+/-", "1", "2.5", "0", "1e9", "10cm", "3in", "90deg", "\"s\"", "\n", "at", "r", "h", "#c\n", "//c\n", "5xx", "@",
    "if", "then", "else", "and", "or", "not", "rect", "circle", "polygon", "path", "line_to", "arc_to", "close", "subtract", "extrude", "revolve", "select_faces", "nearest_face",
    "edges_of", "count", "area", "on", "origin", "points", "dir", "center", "surface", "normal", "angle", "axis_dir", "\"xy\"", "\"zx\"", "\"ccw\"", "[[0, 0], [1, 0], [0, 1]]", "[0, 1]", "2mm", "1rad",
];

fn feed(src: &str) { let (_, d, _) = fk::compile(src); let _ = d.len(); }

#[test]
fn random_bytes_never_panic() {
    let mut r = Rng(0xF00D);
    for _ in 0..3000 {
        let n = (r.next() % 80) as usize;
        let bytes: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
        feed(&String::from_utf8_lossy(&bytes));
    }
}

#[test]
fn random_token_sequences_never_panic() {
    let mut r = Rng(0xBEEF);
    for _ in 0..4000 {
        let n = (r.next() % 40) as usize;
        let s: Vec<&str> = (0..n).map(|_| TOKENS[(r.next() % TOKENS.len() as u64) as usize]).collect();
        feed(&s.join(" "));
    }
}

/// Documents shaped like real sketch, selection, logic and unit code with random corruption: still no panic.
#[test]
fn mutated_valid_documents_never_panic() {
    let docs = [
        "let s = path([0, 0]) |> line_to([4, 0]) |> arc_to([4, 2], center: [4, 1], dir: \"ccw\") |> close() |> subtract(circle(0.5, at: [1, 1]))\nexport s |> extrude(h: 2mm)",
        "let b = box(2, 2, 2)\nlet f = select_faces(b, surface: \"plane\", normal: [0, 0, 1])\nexport fillet(b, edges: edges_of(f), r: 0.1)",
        "let n = 3\nexport if n > 2 and not (n == 5) then rect(2, 2, on: \"zx\", origin: [0, 1, 0]) |> extrude(h: 1) else box(1, 1, 1)",
        "export revolve(polygon([[1, 0], [2, 0], [2, 1]]), axis_dir: [0, 1, 0], angle: 90deg)",
    ];
    let mut r = Rng(0xC0DE);
    for _ in 0..4000 {
        let mut b: Vec<u8> = docs[(r.next() % docs.len() as u64) as usize].bytes().collect();
        for _ in 0..1 + r.next() % 4 {
            if b.is_empty() { break; }
            let i = (r.next() % b.len() as u64) as usize;
            match r.next() % 3 { 0 => { b.remove(i); } 1 => b[i] = r.next() as u8, _ => { let t = TOKENS[(r.next() % TOKENS.len() as u64) as usize]; b.splice(i..i, t.bytes()); } }
        }
        feed(&String::from_utf8_lossy(&b));
    }
}

#[test]
fn pathological_documents_are_bounded() {
    feed(&format!("export {}1{}", "(".repeat(100_000), ")".repeat(100_000)));
    feed(&format!("export {}", "-".repeat(100_000)));
    feed(&format!("export {}", "[".repeat(100_000)));
    feed("let n = 100000\nlet a = for i in 0..n, j in 0..n, k in 0..n -> i + j + k");
    feed("fn f(a) = g(a)\nfn g(a) = f(a)\nexport f(1)");
    feed("fn f(a) = [a, a]\nfn g(a) = f(f(f(f(f(f(f(f(f(f(f(f(f(f(f(f(f(f(f(f(a)))))))))))))))))))\nexport g(1)");
    feed("export 0..99999999999");
    feed("export 1e999");
    feed(&format!("export {}", "1 + ".repeat(200_000) + "1"));
    feed(&format!("export {}", "true and ".repeat(200_000) + "true"));
    feed(&format!("export {}", "not ".repeat(100_000) + "true"));
    feed(&format!("export {}1 else 2{}", "if true then ".repeat(5_000), " ".repeat(10)));
    feed(&format!("export {}", "path([0, 0]) |> line_to([1, 0]) ".repeat(20_000)));
}
