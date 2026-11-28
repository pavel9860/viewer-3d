//! The front end must never panic or hang, whatever the input: random bytes and random token sequences, fixed seed.
use kcore::Rng;

const TOKENS: &[&str] = &[
    "let", "fn", "assert", "export", "for", "in", "true", "false", "box", "cylinder", "cut", "volume", "x", "y", "n", "pi", "(", ")", "[", "]", ",", ":", "=", "|>", "..", "->",
    "+", "-", "*", "/", "<", "<=", ">", ">=", "==", "!=", "~", "\u{b1}", "+/-", "1", "2.5", "0", "1e9", "10cm", "3in", "90deg", "\"s\"", "\n", "at", "r", "h", "#c\n", "//c\n", "5xx", "@",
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
}
