//! Recursive-descent parser with error recovery.
//!
//! Grammar (EBNF; `a |> f(x)` is sugar for `f(a, x)`):
//! ```text
//! program = { item } ;
//! item    = "let" NAME "=" expr | "fn" NAME "(" [ NAME { "," NAME } ] ")" "=" expr
//!         | "assert" expr [ "~" add ( "±" | "+/-" ) add ] | "export" expr ;
//! expr    = "for" NAME "in" range { "," NAME "in" range } "->" expr
//!         | "if" expr "then" expr "else" expr | pipe ;      (the `else` branch extends as far right as possible)
//! pipe    = or { "|>" NAME [ "(" args ")" ] } ;
//! or      = and { "or" and } ;   and = not { "and" not } ;   not = "not" not | cmp ;
//! cmp     = range [ ( "<" | "<=" | ">" | ">=" | "==" | "!=" ) range ] ;   (no chains: `a < b < c` is an error)
//! range   = add [ ".." add ] ;
//! add     = mul { ( "+" | "-" ) mul } ;   mul = unary { ( "*" | "/" ) unary } ;   unary = "-" unary | primary ;
//! primary = NUMBER [UNIT] | STRING | "true" | "false" | NAME [ "(" args ")" ] | "[" [ expr { "," expr } ] "]" | "(" expr ")" ;
//! args    = [ arg { "," arg } ] ;  arg = [ NAME ":" ] expr ;   (positional arguments precede keyword ones)
//! ```
//! Numbers take an optional unit suffix (`mm` default, `cm`, `m`, `in`, `deg`, `rad`); `#` and `//` start comments.
//! After an error the parser skips to the next `let`/`fn`/`assert`/`export`, so one pass reports several errors.
use super::ast::*;
use super::lex::{lex, Tok, Token};
use crate::diag::{Diag, Span};

const MAX_DEPTH: usize = 128;

struct Parser { toks: Vec<Token>, pos: usize, diags: Vec<Diag>, depth: usize }
/// The error itself is already in `diags`.
type R<T> = Result<T, ()>;

/// Parse a document: all items that could be parsed, plus every lexical and syntax error found.
pub fn parse(src: &str) -> (Program, Vec<Diag>) {
    let (toks, diags) = lex(src);
    let mut p = Parser { toks, pos: 0, diags, depth: 0 };
    let mut items = Vec::new();
    while p.peek() != &Tok::Eof {
        match p.item() {
            Ok(i) => items.push(i),
            Err(()) => p.sync(),
        }
    }
    p.diags.sort_by_key(|d| d.span.lo);
    (Program { items }, p.diags)
}

impl Parser {
    fn peek(&self) -> &Tok { &self.toks[self.pos].tok }
    fn peek_at(&self, k: usize) -> &Tok { &self.toks[(self.pos + k).min(self.toks.len() - 1)].tok }
    fn span(&self) -> Span { self.toks[self.pos].span }
    fn prev_span(&self) -> Span { self.toks[self.pos.saturating_sub(1)].span }
    fn bump(&mut self) -> Token { let t = self.toks[self.pos].clone(); if t.tok != Tok::Eof { self.pos += 1; } t }
    fn eat(&mut self, t: &Tok) -> bool { if self.peek() == t { self.bump(); true } else { false } }
    fn err<T>(&mut self, msg: String, hint: Option<&str>) -> R<T> {
        let mut d = Diag::new("E_SYNTAX", msg, self.span());
        d.hint = hint.map(str::to_string);
        self.diags.push(d);
        Err(())
    }
    fn expect(&mut self, t: Tok, what: &str) -> R<Span> {
        if self.peek() == &t { return Ok(self.bump().span); }
        let msg = format!("expected {what}, found {}", self.peek().describe());
        self.err(msg, None)
    }
    fn name(&mut self, what: &str) -> R<(String, Span)> {
        if let Tok::Ident(n) = self.peek().clone() { let s = self.bump().span; return Ok((n, s)); }
        let msg = format!("expected {what}, found {}", self.peek().describe());
        self.err(msg, None)
    }
    /// Skip to the next item keyword (at least one token, so recovery always progresses).
    fn sync(&mut self) {
        self.bump();
        while !matches!(self.peek(), Tok::Let | Tok::Fn | Tok::Assert | Tok::Export | Tok::Eof) { self.bump(); }
    }

    fn item(&mut self) -> R<Item> {
        let start = self.span();
        match self.peek().clone() {
            Tok::Let => {
                self.bump();
                let (name, name_span) = self.name("a name after `let`")?;
                self.expect(Tok::Assign, "`=`")?;
                let value = match self.expr() {
                    Ok(e) => e,
                    // keep the binding so later uses of the name do not cascade into "unknown name"
                    Err(()) => { let sp = self.span(); self.sync_keep(); Expr { kind: ExprKind::Error, span: sp } }
                };
                Ok(Item::Let { name, name_span, span: start.to(self.prev_span()), value })
            }
            Tok::Fn => {
                self.bump();
                let (name, name_span) = self.name("a function name after `fn`")?;
                self.expect(Tok::LParen, "`(`")?;
                let mut params = Vec::new();
                while self.peek() != &Tok::RParen {
                    params.push(self.name("a parameter name")?);
                    if !self.eat(&Tok::Comma) { break; }
                }
                self.expect(Tok::RParen, "`)`")?;
                self.expect(Tok::Assign, "`=` before the function body")?;
                let body = self.expr()?;
                Ok(Item::Fn { name, name_span, params, span: start.to(self.prev_span()), body })
            }
            Tok::Assert => {
                self.bump();
                let cond = self.expr()?;
                let approx = if self.eat(&Tok::Tilde) {
                    let want = self.add()?;
                    if !self.eat(&Tok::PlusMinus) { return self.err(format!("expected `±` (or `+/-`) and a tolerance, found {}", self.peek().describe()), Some("write: assert value ~ target ± tolerance")); }
                    Some((want, self.add()?))
                } else { None };
                Ok(Item::Assert { cond, approx, span: start.to(self.prev_span()) })
            }
            Tok::Export => { self.bump(); let value = self.expr()?; Ok(Item::Export { value, span: start.to(self.prev_span()) }) }
            t => self.err(format!("expected `let`, `fn`, `assert` or `export`, found {}", t.describe()), Some("every top-level line starts with one of those keywords")),
        }
    }
    /// Recovery inside a `let` value: skip to the next item keyword without consuming it.
    fn sync_keep(&mut self) {
        while !matches!(self.peek(), Tok::Let | Tok::Fn | Tok::Assert | Tok::Export | Tok::Eof) { self.bump(); }
    }

    fn expr(&mut self) -> R<Expr> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { self.depth -= 1; return self.err("expression nested too deeply".into(), Some("split it into several `let` bindings")); }
        let r = match self.peek() { Tok::For => self.comprehension(), Tok::If => self.conditional(), _ => self.pipe() };
        self.depth -= 1;
        r
    }
    fn comprehension(&mut self) -> R<Expr> {
        let lo = self.bump().span;
        let mut gens = Vec::new();
        loop {
            let (var, span) = self.name("a loop variable")?;
            self.expect(Tok::In, "`in`")?;
            gens.push(Gen { var, span, range: self.range()? });
            if !self.eat(&Tok::Comma) { break; }
        }
        self.expect(Tok::Arrow, "`->` before the comprehension body")?;
        let body = self.expr()?;
        let span = lo.to(body.span);
        Ok(Expr { kind: ExprKind::For { gens, body: Box::new(body) }, span })
    }
    fn conditional(&mut self) -> R<Expr> {
        let lo = self.bump().span;
        let c = self.expr()?;
        self.expect(Tok::Then, "`then` after the condition")?;
        let a = self.expr()?;
        if self.peek() != &Tok::Else { return self.err(format!("expected `else`, found {}", self.peek().describe()), Some("every `if` needs both branches: if c then a else b")); }
        self.bump();
        let b = self.expr()?;
        let span = lo.to(b.span);
        Ok(Expr { kind: ExprKind::If(Box::new(c), Box::new(a), Box::new(b)), span })
    }
    /// One more link of a left-nested chain (`a + b + c`, `a and b`, `x |> f |> g`). The tree is as deep as the chain
    /// is long and later passes recurse on it, so every link counts as nesting.
    fn link(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { return self.err("expression has too many chained operators".into(), Some("split it into several `let` bindings")); }
        Ok(())
    }
    /// Run a chain parser; the links it added do not outlive it (also when it fails).
    fn chain(&mut self, f: impl FnOnce(&mut Self) -> R<Expr>) -> R<Expr> { let d = self.depth; let r = f(self); self.depth = d; r }
    fn or(&mut self) -> R<Expr> {
        self.chain(|p| {
            let mut lhs = p.and()?;
            while p.eat(&Tok::Or) { p.link()?; let rhs = p.and()?; lhs = Expr { span: lhs.span.to(rhs.span), kind: ExprKind::Or(Box::new(lhs), Box::new(rhs)) }; }
            Ok(lhs)
        })
    }
    fn and(&mut self) -> R<Expr> {
        self.chain(|p| {
            let mut lhs = p.not()?;
            while p.eat(&Tok::And) { p.link()?; let rhs = p.not()?; lhs = Expr { span: lhs.span.to(rhs.span), kind: ExprKind::And(Box::new(lhs), Box::new(rhs)) }; }
            Ok(lhs)
        })
    }
    fn not(&mut self) -> R<Expr> {
        if self.peek() != &Tok::Not { return self.cmp(); }
        let lo = self.bump().span;
        self.depth += 1;
        if self.depth > MAX_DEPTH { self.depth -= 1; return self.err("expression nested too deeply".into(), None); }
        let e = self.not();
        self.depth -= 1;
        let e = e?;
        Ok(Expr { span: lo.to(e.span), kind: ExprKind::Not(Box::new(e)) })
    }
    fn pipe(&mut self) -> R<Expr> {
        self.chain(|p| {
            let mut lhs = p.or()?;
            while p.eat(&Tok::Pipe) {
                p.link()?;
                let (name, name_span) = p.name("a function name after `|>`")?;
                let (lo, mut end) = (lhs.span, name_span);
                let mut args = vec![Arg { name: None, value: lhs }];
                if p.peek() == &Tok::LParen { let (rest, e) = p.args()?; args.extend(rest); end = e; }
                lhs = Expr { span: lo.to(end), kind: ExprKind::Call { name, name_span, args } };
            }
            Ok(lhs)
        })
    }
    fn cmp(&mut self) -> R<Expr> {
        let lhs = self.range()?;
        let op = match self.peek() { Tok::Lt => BinOp::Lt, Tok::Le => BinOp::Le, Tok::Gt => BinOp::Gt, Tok::Ge => BinOp::Ge, Tok::EqEq => BinOp::Eq, Tok::Ne => BinOp::Ne, _ => return Ok(lhs) };
        self.bump();
        let rhs = self.range()?;
        if matches!(self.peek(), Tok::Lt | Tok::Le | Tok::Gt | Tok::Ge | Tok::EqEq | Tok::Ne) {
            return self.err("comparisons do not chain".into(), Some("write `a < b and b < c` instead of `a < b < c`"));
        }
        Ok(Expr { span: lhs.span.to(rhs.span), kind: ExprKind::Bin(op, Box::new(lhs), Box::new(rhs)) })
    }
    fn range(&mut self) -> R<Expr> {
        let lhs = self.add()?;
        if !self.eat(&Tok::DotDot) { return Ok(lhs); }
        let rhs = self.add()?;
        Ok(Expr { span: lhs.span.to(rhs.span), kind: ExprKind::Range(Box::new(lhs), Box::new(rhs)) })
    }
    fn add(&mut self) -> R<Expr> {
        self.chain(|p| {
            let mut lhs = p.mul()?;
            loop {
                let op = match p.peek() { Tok::Plus => BinOp::Add, Tok::Minus => BinOp::Sub, _ => return Ok(lhs) };
                p.bump();
                p.link()?;
                let rhs = p.mul()?;
                lhs = Expr { span: lhs.span.to(rhs.span), kind: ExprKind::Bin(op, Box::new(lhs), Box::new(rhs)) };
            }
        })
    }
    fn mul(&mut self) -> R<Expr> {
        self.chain(|p| {
            let mut lhs = p.unary()?;
            loop {
                let op = match p.peek() { Tok::Star => BinOp::Mul, Tok::Slash => BinOp::Div, _ => return Ok(lhs) };
                p.bump();
                p.link()?;
                let rhs = p.unary()?;
                lhs = Expr { span: lhs.span.to(rhs.span), kind: ExprKind::Bin(op, Box::new(lhs), Box::new(rhs)) };
            }
        })
    }
    fn unary(&mut self) -> R<Expr> {
        if self.peek() != &Tok::Minus { return self.primary(); }
        let lo = self.bump().span;
        self.depth += 1;
        if self.depth > MAX_DEPTH { self.depth -= 1; return self.err("expression nested too deeply".into(), None); }
        let e = self.unary();
        self.depth -= 1;
        let e = e?;
        Ok(Expr { span: lo.to(e.span), kind: ExprKind::Neg(Box::new(e)) })
    }
    fn primary(&mut self) -> R<Expr> {
        let t = self.span();
        let kind = match self.peek().clone() {
            Tok::Num(v, d) => { self.bump(); ExprKind::Num(v, d) }
            Tok::Str(s) => { self.bump(); ExprKind::Str(s) }
            Tok::True => { self.bump(); ExprKind::Bool(true) }
            Tok::False => { self.bump(); ExprKind::Bool(false) }
            Tok::Ident(name) => {
                self.bump();
                if self.peek() != &Tok::LParen { return Ok(Expr { kind: ExprKind::Name(name), span: t }); }
                let (args, end) = self.args()?;
                return Ok(Expr { kind: ExprKind::Call { name, name_span: t, args }, span: t.to(end) });
            }
            Tok::LBrack => {
                self.bump();
                let mut xs = Vec::new();
                while self.peek() != &Tok::RBrack {
                    xs.push(self.expr()?);
                    if !self.eat(&Tok::Comma) { break; }
                }
                let end = self.expect(Tok::RBrack, "`]` or `,`")?;
                return Ok(Expr { kind: ExprKind::List(xs), span: t.to(end) });
            }
            Tok::LParen => {
                self.bump();
                let mut e = self.expr()?;
                let end = self.expect(Tok::RParen, "`)`")?;
                e.span = t.to(end);
                return Ok(e);
            }
            other => return self.err(format!("expected an expression, found {}", other.describe()), None),
        };
        Ok(Expr { kind, span: t })
    }
    /// `( [name:] expr, .. )`; returns the arguments and the span of the closing paren.
    fn args(&mut self) -> R<(Vec<Arg>, Span)> {
        self.expect(Tok::LParen, "`(`")?;
        let mut args: Vec<Arg> = Vec::new();
        while self.peek() != &Tok::RParen {
            let name = match (self.peek().clone(), self.peek_at(1)) {
                (Tok::Ident(n), Tok::Colon) => { let s = self.bump().span; self.bump(); Some((n, s)) }
                _ => None,
            };
            if name.is_none() && args.iter().any(|a| a.name.is_some()) {
                return self.err("positional argument after a keyword argument".into(), Some("put positional arguments first, then `name: value` arguments"));
            }
            args.push(Arg { name, value: self.expr()? });
            if !self.eat(&Tok::Comma) { break; }
        }
        let end = self.expect(Tok::RParen, "`)` or `,`")?;
        Ok((args, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn errs(s: &str) -> Vec<(String, u32, u32)> { parse(s).1.into_iter().map(|d| (d.message, d.span.lo, d.span.hi)).collect() }
    #[test] fn pipe_is_first_argument() {
        let (p, d) = parse("let a = x |> f(k: 1)");
        assert!(d.is_empty());
        match &p.items[0] { Item::Let { value: Expr { kind: ExprKind::Call { name, args, .. }, .. }, .. } => {
            assert_eq!(name, "f"); assert_eq!(args.len(), 2); assert!(args[0].name.is_none()); assert_eq!(args[1].name.as_ref().map(|n| n.0.as_str()), Some("k"));
        } o => panic!("{o:?}") }
    }
    #[test] fn all_forms_parse() {
        let s = "fn sq(a) = a * a\nlet v = [1, 2cm, -3]\nlet l = for i in 0..3, j in 0..2 -> [i, j]\nassert sq(2) ~ 4 ± 0.1\nassert 1 < 2\nexport v";
        let (p, d) = parse(s);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(p.items.len(), 6);
    }
    #[test] fn several_errors_one_pass() {
        let e = errs("let a = \nlet b = (1 +\nfn f(x = 1\nexport 5\nassert 1 ~ 2");
        assert_eq!(e.len(), 4, "{e:?}");
        assert_eq!(e[0].1, 9); // `let` where an expression was expected
        assert!(e[3].0.contains("±"));
    }
    #[test] fn failed_let_keeps_its_name() {
        let (p, d) = parse("let a = )\nlet b = a");
        assert_eq!(d.len(), 1);
        assert_eq!(p.items.len(), 2);
        assert!(matches!(&p.items[0], Item::Let { value: Expr { kind: ExprKind::Error, .. }, .. }));
    }
    #[test] fn logic_precedence_and_chains() {
        let (p, d) = parse("let a = not x and y or (if p then 1 else 2)");
        assert!(d.is_empty(), "{d:?}");
        match &p.items[0] { Item::Let { value: Expr { kind: ExprKind::Or(l, r), .. }, .. } => {
            assert!(matches!(&l.kind, ExprKind::And(n, _) if matches!(n.kind, ExprKind::Not(_))));
            assert!(matches!(r.kind, ExprKind::If(..)));
        } o => panic!("{o:?}") }
        assert!(errs("export 1 < 2 < 3")[0].0.contains("do not chain"));
        assert!(errs("export if a then b")[0].0.contains("expected `else`"));
    }
    #[test] fn keyword_order_and_depth() {
        assert!(errs("export f(a: 1, 2)")[0].0.contains("positional"));
        let deep = format!("export {}1{}", "(".repeat(5000), ")".repeat(5000));
        assert!(errs(&deep)[0].0.contains("too deeply"));
    }
}
