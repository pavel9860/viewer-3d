//! Syntax tree with spans. Pipes are desugared by the parser (`a |> f(k: v)` is `f(a, k: v)`).
use crate::diag::Span;
use crate::units::Dim;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp { Add, Sub, Mul, Div, Lt, Le, Gt, Ge, Eq, Ne }
impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self { BinOp::Add => "+", BinOp::Sub => "-", BinOp::Mul => "*", BinOp::Div => "/", BinOp::Lt => "<", BinOp::Le => "<=", BinOp::Gt => ">", BinOp::Ge => ">=", BinOp::Eq => "==", BinOp::Ne => "!=" }
    }
}

#[derive(Clone, Debug)]
pub struct Expr { pub kind: ExprKind, pub span: Span }

/// One call argument: `name: value` or positional.
#[derive(Clone, Debug)]
pub struct Arg { pub name: Option<(String, Span)>, pub value: Expr }

/// `for var in range`
#[derive(Clone, Debug)]
pub struct Gen { pub var: String, pub span: Span, pub range: Expr }

#[derive(Clone, Debug)]
pub enum ExprKind {
    /// value in mm / radians and its dimension (`5` is plain, `5mm` a length)
    Num(f64, Dim),
    Bool(bool),
    Str(String),
    Name(String),
    List(Vec<Expr>),
    /// `a..b`: the integers a, a+1, .., b-1
    Range(Box<Expr>, Box<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    /// short-circuit: the right side is only evaluated when the left side does not decide
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    /// `if c then a else b`: only the chosen branch is evaluated
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Call { name: String, name_span: Span, args: Vec<Arg> },
    /// `for i in r1, j in r2 -> body`: one body per index tuple, first variable outermost
    For { gens: Vec<Gen>, body: Box<Expr> },
    /// a part that failed to parse (already reported); lowering stays silent about it
    Error,
}

#[derive(Clone, Debug)]
pub enum Item {
    Let { name: String, name_span: Span, value: Expr, span: Span },
    Fn { name: String, name_span: Span, params: Vec<(String, Span)>, body: Expr, span: Span },
    /// `assert cond` or `assert a ~ want ± tol` (`approx`)
    Assert { cond: Expr, approx: Option<(Expr, Expr)>, span: Span },
    Export { value: Expr, span: Span },
}

#[derive(Clone, Debug, Default)]
pub struct Program { pub items: Vec<Item> }
