//! Decimal text to `f64`, correctly rounded: results are bit-identical to `str::parse::<f64>`.
//!
//! Grammar accepted (the one `str::parse` accepts): `[+-] digits [. digits] [(e|E) [+-] digits]` with at least
//! one mantissa digit. Exact fast path (Clinger): a mantissa of at most 2^53 scaled by a power of ten up to 10^22
//! is one correctly rounded IEEE multiplication or division. Everything else (long mantissas, large exponents,
//! malformed text) goes to `str::parse`, which also decides validity.

const POW10: [f64; 23] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22];
const EXACT: u64 = 1 << 53;

pub fn parse(s: &[u8]) -> Option<f64> {
    fast(s).or_else(|| std::str::from_utf8(s).ok()?.parse().ok())
}

/// `None`: not decidable on the fast path (not necessarily malformed)
fn fast(s: &[u8]) -> Option<f64> {
    let (neg, mut i) = match s.first()? { b'-' => (true, 1), b'+' => (false, 1), _ => (false, 0) };
    let (mut m, mut sig, mut digits, mut exp) = (0u64, 0u32, 0u32, 0i32);
    let mut frac = false;
    while let Some(&c) = s.get(i) {
        match c {
            b'0'..=b'9' => {
                digits += 1;
                exp -= frac as i32;
                if m != 0 || c != b'0' { sig += 1; if sig > 19 { return None; } m = m * 10 + (c - b'0') as u64; }
            }
            b'.' if !frac => frac = true,
            _ => break,
        }
        i += 1;
    }
    if digits == 0 { return None; }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        i += 1;
        let eneg = match s.get(i) { Some(b'-') => { i += 1; true } Some(b'+') => { i += 1; false } _ => false };
        let (mut e, mut n) = (0i32, 0);
        while let Some(c @ b'0'..=b'9') = s.get(i) { e = e * 10 + (c - b'0') as i32; n += 1; i += 1; if n > 4 { return None; } }
        if n == 0 { return None; }
        exp += if eneg { -e } else { e };
    }
    if i != s.len() || m > EXACT { return None; }
    let v = m as f64;
    let v = match exp { 0 => v, 1..=22 => v * POW10[exp as usize], -22..=-1 => v / POW10[-exp as usize], _ => return None };
    Some(if neg { -v } else { v })
}
