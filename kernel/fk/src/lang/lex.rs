//! Lexer: text to tokens with spans. Never fails: a bad character or unit is reported and skipped.
use crate::diag::{Diag, Span};
use crate::units::{Dim, UNIT_HINT};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f64, Dim), Ident(String), Str(String),
    Let, Fn, Assert, Export, For, In, True, False, If, Then, Else, And, Or, Not,
    LParen, RParen, LBrack, RBrack, Comma, Colon, Assign, Pipe, DotDot, Arrow,
    Plus, Minus, Star, Slash, Lt, Le, Gt, Ge, EqEq, Ne, Tilde, PlusMinus, Eof,
}
impl Tok {
    /// How a token is named in "expected ..., found ..." messages.
    pub fn describe(&self) -> String {
        match self {
            Tok::Num(..) => "a number".into(), Tok::Ident(n) => format!("name `{n}`"), Tok::Str(_) => "a string".into(),
            Tok::Let => "`let`".into(), Tok::Fn => "`fn`".into(), Tok::Assert => "`assert`".into(), Tok::Export => "`export`".into(),
            Tok::For => "`for`".into(), Tok::In => "`in`".into(), Tok::True => "`true`".into(), Tok::False => "`false`".into(),
            Tok::If => "`if`".into(), Tok::Then => "`then`".into(), Tok::Else => "`else`".into(), Tok::And => "`and`".into(), Tok::Or => "`or`".into(), Tok::Not => "`not`".into(),
            Tok::LParen => "`(`".into(), Tok::RParen => "`)`".into(), Tok::LBrack => "`[`".into(), Tok::RBrack => "`]`".into(),
            Tok::Comma => "`,`".into(), Tok::Colon => "`:`".into(), Tok::Assign => "`=`".into(), Tok::Pipe => "`|>`".into(),
            Tok::DotDot => "`..`".into(), Tok::Arrow => "`->`".into(), Tok::Plus => "`+`".into(), Tok::Minus => "`-`".into(),
            Tok::Star => "`*`".into(), Tok::Slash => "`/`".into(), Tok::Lt => "`<`".into(), Tok::Le => "`<=`".into(),
            Tok::Gt => "`>`".into(), Tok::Ge => "`>=`".into(), Tok::EqEq => "`==`".into(), Tok::Ne => "`!=`".into(),
            Tok::Tilde => "`~`".into(), Tok::PlusMinus => "`±`".into(), Tok::Eof => "end of input".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Token { pub tok: Tok, pub span: Span }

/// Unit suffix to factor and dimension: lengths to mm, angles to radians.
pub fn unit_factor(u: &str) -> Option<(f64, Dim)> {
    Some(match u {
        "mm" => (1.0, Dim::LEN), "cm" => (10.0, Dim::LEN), "m" => (1000.0, Dim::LEN), "in" => (25.4, Dim::LEN),
        "rad" => (1.0, Dim::ANG), "deg" => (std::f64::consts::PI / 180.0, Dim::ANG), _ => return None,
    })
}

fn at(b: &[u8], i: usize) -> u8 { b.get(i).copied().unwrap_or(0) }

/// Tokenize `src`; the last token is always `Eof`.
pub fn lex(src: &str) -> (Vec<Token>, Vec<Diag>) {
    let b = src.as_bytes();
    let (mut out, mut diags, mut i) = (Vec::new(), Vec::new(), 0usize);
    let is_id = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    while i < b.len() {
        let c = b[i];
                let start = i;
        let tok = match c {
            b' ' | b'\t' | b'\r' | b'\n' => { i += 1; continue; }
            b'#' => { while i < b.len() && b[i] != b'\n' { i += 1; } continue; }
            b'/' if at(b, i + 1) == b'/' => { while i < b.len() && b[i] != b'\n' { i += 1; } continue; }
            b'0'..=b'9' => {
                while at(b, i).is_ascii_digit() { i += 1; }
                if at(b, i) == b'.' && at(b, i + 1).is_ascii_digit() { i += 1; while at(b, i).is_ascii_digit() { i += 1; } }
                if matches!(at(b, i), b'e' | b'E') && (at(b, i + 1).is_ascii_digit() || (matches!(at(b, i + 1), b'+' | b'-') && at(b, i + 2).is_ascii_digit())) {
                    i += 2;
                    while at(b, i).is_ascii_digit() { i += 1; }
                }
                let mut v: f64 = src[start..i].parse().unwrap_or(f64::NAN);
                let us = i;
                let mut dim = Dim::NONE;
                while at(b, i).is_ascii_alphabetic() { i += 1; }
                if i > us {
                    match unit_factor(&src[us..i]) {
                        Some((f, d)) => { v *= f; dim = d; }
                        None => diags.push(Diag::new("E_UNIT", format!("unknown unit `{}`", &src[us..i]), Span::new(us, i)).hint(UNIT_HINT)),
                    }
                }
                if !v.is_finite() { diags.push(Diag::new("E_NUMBER", "number out of range", Span::new(start, i))); v = 0.0; }
                Tok::Num(v, dim)
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                while is_id(at(b, i)) { i += 1; }
                match &src[start..i] {
                    "let" => Tok::Let, "fn" => Tok::Fn, "assert" => Tok::Assert, "export" => Tok::Export,
                    "for" => Tok::For, "in" => Tok::In, "true" => Tok::True, "false" => Tok::False,
                    "if" => Tok::If, "then" => Tok::Then, "else" => Tok::Else, "and" => Tok::And, "or" => Tok::Or, "not" => Tok::Not,
                    s => Tok::Ident(s.to_string()),
                }
            }
            b'"' => {
                i += 1;
                let mut s = String::new();
                loop {
                    match b.get(i) {
                        None | Some(b'\n') => { diags.push(Diag::new("E_LEX", "unterminated string", Span::new(start, i)).hint("close the string with `\"`")); break; }
                        Some(b'"') => { i += 1; break; }
                        Some(b'\\') if matches!(at(b, i + 1), b'"' | b'\\') => { s.push(at(b, i + 1) as char); i += 2; }
                        Some(_) => { let ch = src[i..].chars().next().unwrap_or(' '); s.push(ch); i += ch.len_utf8(); }
                    }
                }
                Tok::Str(s)
            }
            _ => {
                let two = |t: Tok| (t, 2);
                let (t, n) = match (c, at(b, i + 1)) {
                    (b'|', b'>') => two(Tok::Pipe), (b'.', b'.') => two(Tok::DotDot), (b'-', b'>') => two(Tok::Arrow),
                    (b'<', b'=') => two(Tok::Le), (b'>', b'=') => two(Tok::Ge), (b'=', b'=') => two(Tok::EqEq), (b'!', b'=') => two(Tok::Ne),
                    (b'+', b'/') if at(b, i + 2) == b'-' => (Tok::PlusMinus, 3),
                    (b'(', _) => (Tok::LParen, 1), (b')', _) => (Tok::RParen, 1), (b'[', _) => (Tok::LBrack, 1), (b']', _) => (Tok::RBrack, 1),
                    (b',', _) => (Tok::Comma, 1), (b':', _) => (Tok::Colon, 1), (b'=', _) => (Tok::Assign, 1),
                    (b'+', _) => (Tok::Plus, 1), (b'-', _) => (Tok::Minus, 1), (b'*', _) => (Tok::Star, 1), (b'/', _) => (Tok::Slash, 1),
                    (b'<', _) => (Tok::Lt, 1), (b'>', _) => (Tok::Gt, 1), (b'~', _) => (Tok::Tilde, 1),
                    _ => {
                        let ch = src[i..].chars().next().unwrap_or(' ');
                        i += ch.len_utf8();
                        if ch == '\u{b1}' { out.push(Token { tok: Tok::PlusMinus, span: Span::new(start, i) }); }
                        else { diags.push(Diag::new("E_LEX", format!("unexpected character `{ch}`"), Span::new(start, i))); }
                        continue;
                    }
                };
                i += n;
                t
            }
        };
        out.push(Token { tok, span: Span::new(start, i) });
    }
    out.push(Token { tok: Tok::Eof, span: Span::new(b.len(), b.len()) });
    (out, diags)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn toks(s: &str) -> Vec<Tok> { lex(s).0.into_iter().map(|t| t.tok).collect() }
    #[test] fn numbers_units_ranges() {
        assert_eq!(toks("10cm 0..8 1.5e1 2in"), vec![Tok::Num(100.0, Dim::LEN), Tok::Num(0.0, Dim::NONE), Tok::DotDot, Tok::Num(8.0, Dim::NONE), Tok::Num(15.0, Dim::NONE), Tok::Num(50.8, Dim::LEN), Tok::Eof]);
    }
    #[test] fn units_carry_dimensions_and_keywords_lex() {
        assert_eq!(toks("90deg 2mm"), vec![Tok::Num(90.0 * std::f64::consts::PI / 180.0, Dim::ANG), Tok::Num(2.0, Dim::LEN), Tok::Eof]);
        assert_eq!(toks("if a and not b or c then d else e"), vec![Tok::If, Tok::Ident("a".into()), Tok::And, Tok::Not, Tok::Ident("b".into()), Tok::Or, Tok::Ident("c".into()), Tok::Then, Tok::Ident("d".into()), Tok::Else, Tok::Ident("e".into()), Tok::Eof]);
    }
    #[test] fn operators_and_comments() {
        assert_eq!(toks("a |> f # c\n// d\n~ ± +/- ->"), vec![Tok::Ident("a".into()), Tok::Pipe, Tok::Ident("f".into()), Tok::Tilde, Tok::PlusMinus, Tok::PlusMinus, Tok::Arrow, Tok::Eof]);
    }
    #[test] fn errors_have_spans() {
        let (t, d) = lex("let a = 5xx @ \"abc");
        assert_eq!(d.len(), 3);
        assert_eq!((d[0].code, d[0].span), ("E_UNIT", Span::new(9, 11)));
        assert_eq!((d[1].code, d[1].span), ("E_LEX", Span::new(12, 13)));
        assert_eq!(d[2].code, "E_LEX");
        assert_eq!(t.last().map(|t| t.tok.clone()), Some(Tok::Eof));
    }
}
