//! Dimensions: a quantity's unit as exponents of length (mm) and angle (rad). Checked at lowering, never at run time.
//!
//! Rules (one place, so the language document and the code cannot drift):
//! - a literal `5mm` has dimension length, `90deg` angle, `5` is a *plain* number (`Dim::NONE`);
//! - `+`, `-` and comparisons need equal dimensions, except that a plain number adopts the other side's dimension
//!   (`5 + 3mm` is a length, `volume(a) ~ 24 ± 1` compares volumes);
//! - `*` adds exponents, `/` subtracts them (`mm * mm` is an area, `volume / area` a length);
//! - a parameter of dimension D accepts D or a plain number: a plain number is mm where a length is expected and
//!   radians where an angle is expected (the `deg` unit converts to radians when written).
use std::fmt;

/// Exponents of length and angle. `Dim::ANY` is only used by parameters that accept every dimension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dim { pub len: i8, pub ang: i8 }
impl Dim {
    pub const NONE: Dim = Dim { len: 0, ang: 0 };
    pub const LEN: Dim = Dim { len: 1, ang: 0 };
    pub const ANG: Dim = Dim { len: 0, ang: 1 };
    pub const AREA: Dim = Dim { len: 2, ang: 0 };
    pub const VOL: Dim = Dim { len: 3, ang: 0 };
    pub const ANY: Dim = Dim { len: i8::MAX, ang: i8::MAX };

    /// A value of dimension `self` may be passed where `want` is expected.
    pub fn fits(self, want: Dim) -> bool { want == Dim::ANY || self == want || self == Dim::NONE }
    /// The common dimension of the two sides of `+`, `-`, a comparison or the two branches of `if`.
    pub fn unify(self, o: Dim) -> Option<Dim> { if self == o || o == Dim::NONE { Some(self) } else if self == Dim::NONE { Some(o) } else { None } }
    fn clamp(x: i16) -> i8 { x.clamp(-100, 100) as i8 }
    #[allow(clippy::should_implement_trait)] // dimension arithmetic, not an operator on a number type
    pub fn mul(self, o: Dim) -> Dim { Dim { len: Self::clamp(self.len as i16 + o.len as i16), ang: Self::clamp(self.ang as i16 + o.ang as i16) } }
    #[allow(clippy::should_implement_trait)]
    pub fn div(self, o: Dim) -> Dim { Dim { len: Self::clamp(self.len as i16 - o.len as i16), ang: Self::clamp(self.ang as i16 - o.ang as i16) } }
    /// Square root: both exponents must be even.
    pub fn sqrt(self) -> Option<Dim> { (self.len % 2 == 0 && self.ang % 2 == 0).then_some(Dim { len: self.len / 2, ang: self.ang / 2 }) }
    pub fn name(self) -> String {
        match self {
            Dim::NONE => "number".into(), Dim::LEN => "length (mm)".into(), Dim::ANG => "angle (rad)".into(),
            Dim::AREA => "area (mm\u{b2})".into(), Dim::VOL => "volume (mm\u{b3})".into(), Dim::ANY => "any number".into(),
            d => {
                let part = |u: &str, e: i8| match e { 0 => None, 1 => Some(u.to_string()), e => Some(format!("{u}^{e}")) };
                [part("mm", d.len), part("rad", d.ang)].into_iter().flatten().collect::<Vec<_>>().join("\u{b7}")
            }
        }
    }
}
impl fmt::Display for Dim { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str(&self.name()) } }

/// Appended to every unit diagnostic.
pub const UNIT_HINT: &str = "lengths: mm cm m in; angles: deg rad; a plain number is mm for a length and radians for an angle (write 90deg, not 90)";

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn arithmetic_and_names() {
        assert_eq!(Dim::LEN.mul(Dim::LEN), Dim::AREA);
        assert_eq!(Dim::VOL.div(Dim::AREA), Dim::LEN);
        assert_eq!(Dim::AREA.sqrt(), Some(Dim::LEN));
        assert_eq!(Dim::LEN.sqrt(), None);
        assert_eq!(Dim::LEN.unify(Dim::ANG), None);
        assert_eq!(Dim::NONE.unify(Dim::ANG), Some(Dim::ANG));
        assert_eq!(Dim { len: 1, ang: 2 }.name(), "mm\u{b7}rad^2");
        assert_eq!(Dim::LEN.mul(Dim { len: 100, ang: 0 }).len, 100, "exponents saturate instead of overflowing");
    }
}
