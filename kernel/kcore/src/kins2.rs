//! KINS v2 chunk decoder (format: `kernel/KINS2.md`): the columns of one part level for the renderer. Pure functions on slices,
//! no allocation, no panics on damaged input (a short or inconsistent stream returns `None`). The encoders are in `meshio` (Rust)
//! and `cadcore` (C++); `web/kins2.js` calls this through `wasm/`.
//!
//! Quantization declared by the format (user decision U3, provisional): positions `QUANT_BITS` per axis inside the part's box,
//! normals octahedral `NORMAL_BITS` per component, vertices split where corner normals differ by `NORMAL_SPLIT_DEG` degrees.
pub const QUANT_BITS: u32 = 16;
pub const NORMAL_BITS: u32 = 12;
pub const NORMAL_SPLIT_DEG: f64 = 1.0;
/// values per bit-width block of the vertex codec
pub const BLOCK: usize = 64;

struct Rd<'a> { s: &'a [u8], p: usize, bad: bool }
impl Rd<'_> {
    #[inline(always)]
    fn u8(&mut self) -> u32 { match self.s.get(self.p) { Some(&b) => { self.p += 1; b as u32 } None => { self.bad = true; 0 } } }
    #[inline(always)]
    fn varint(&mut self) -> u32 {
        let mut v = self.u8();
        if v & 0x80 != 0 {
            v &= 0x7f;
            let mut s = 7;
            loop { let b = self.u8(); v |= (b & 0x7f) << s; if b & 0x80 == 0 || self.bad || s > 28 { break; } s += 7; }
        }
        v
    }
}

/// `cols` columns of `n` u16 values (block bit-packed zigzag deltas), interleaved into `out[n * cols]`; returns the bytes read
pub fn read_columns(src: &[u8], n: usize, cols: usize, out: &mut [u16]) -> Option<usize> {
    if out.len() < n * cols { return None; }
    let mut r = Rd { s: src, p: 0, bad: false };
    for c in 0..cols {
        let mut prev = 0u32;
        let mut b = 0;
        while b < n {
            let m = BLOCK.min(n - b);
            let w = r.u8();
            if w > 17 { return None; }
            if w == 0 { for i in 0..m { out[(b + i) * cols + c] = prev as u16; } b += m; continue; }
            let (mut acc, mut bits, mask) = (0u32, 0u32, (1u32 << w) - 1);
            for i in 0..m {
                while bits < w { acc |= r.u8() << bits; bits += 8; }
                let z = acc & mask;
                acc >>= w; bits -= w;
                prev = prev.wrapping_add((z >> 1) ^ (z & 1).wrapping_neg()) & 0xffff;
                out[(b + i) * cols + c] = prev as u16;
            }
            b += m;
        }
    }
    if r.bad { None } else { Some(r.p) }
}

/// 3 x `nt` corners: `d = next - index`, 0 a new vertex; indices at or past `nv` make the stream invalid
pub fn read_indices(src: &[u8], nt: usize, nv: usize, out: &mut [u32]) -> Option<usize> {
    if out.len() < 3 * nt { return None; }
    let mut r = Rd { s: src, p: 0, bad: false };
    let mut next = 0u32;
    for o in out[..3 * nt].iter_mut() {
        let d = r.varint();
        if d == 0 { *o = next; next += 1; } else if d <= next { *o = next - d; } else { return None; }
    }
    if r.bad || next as usize > nv { None } else { Some(r.p) }
}

/// `n` zigzag-delta varints (`plus1`: stored as value + 1, so 0xFFFFFFFF is 0)
pub fn read_deltas(src: &[u8], n: usize, plus1: bool, out: &mut [u32]) -> Option<usize> {
    if out.len() < n { return None; }
    let mut r = Rd { s: src, p: 0, bad: false };
    let mut prev = 0u32;
    for o in out[..n].iter_mut() {
        let z = r.varint();
        prev = prev.wrapping_add((z >> 1) ^ (z & 1).wrapping_neg());
        *o = if plus1 { prev.wrapping_sub(1) } else { prev };
    }
    if r.bad { None } else { Some(r.p) }
}

/// the box of a part and the scale of its quantization: `lo[k] + q * (hi[k] - lo[k]) / (2^qbits - 1)`
fn dequant(q: &[u16], n: usize, lo: &[f64; 3], hi: &[f64; 3], qbits: u32, out: &mut [f32]) {
    let qm = ((1u32 << qbits) - 1) as f64;
    let sc = [(hi[0] - lo[0]) / qm, (hi[1] - lo[1]) / qm, (hi[2] - lo[2]) / qm];
    for i in 0..n { for k in 0..3 { out[3 * i + k] = (lo[k] + q[3 * i + k] as f64 * sc[k]) as f32; } }
}

/// scratch `u16` words one chunk decode needs: positions, then normals
pub fn scratch_len(nv: usize) -> usize { 5 * nv }

/// One chunk (the bytes after its error): `P` f32 xyz per vertex, `T` u32 x3, `F` u32 per triangle and, when the chunk has normals,
/// `NC` i16 snorm x9 per triangle (the corners' vertex normals, as v1's NRML). Returns whether `NC` was written.
pub fn decode_chunk(src: &[u8], nv: usize, nt: usize, lo: &[f64; 3], hi: &[f64; 3], qbits: u32, nbits: u32,
    scratch: &mut [u16], p: &mut [f32], t: &mut [u32], f: &mut [u32], nc: &mut [i16]) -> Option<bool> {
    if src.len() < 20 || qbits == 0 || qbits > 16 || nbits == 0 || nbits > 16 || scratch.len() < scratch_len(nv) || p.len() < 3 * nv || nc.len() < 9 * nt { return None; }
    let len = |i: usize| u32::from_le_bytes([src[4 * i], src[4 * i + 1], src[4 * i + 2], src[4 * i + 3]]) as usize;
    let (l0, l1, l2) = (len(0), len(1), len(2));
    let mut at = 20usize;
    let seg = |at: usize, l: usize| src.get(at..at.checked_add(l)?);
    let (q, rest) = scratch.split_at_mut(3 * nv);
    read_columns(seg(at, l0)?, nv, 3, q)?;
    dequant(q, nv, lo, hi, qbits, p);
    at += l0;
    let has_n = l1 != 0;
    if has_n {
        let o = &mut rest[..2 * nv];
        read_columns(seg(at, l1)?, nv, 2, o)?;
    }
    at += l1;
    read_indices(seg(at, l2)?, nt, nv, t)?;
    at += l2;
    read_deltas(src.get(at..)?, nt, false, f)?;
    if has_n {
        // octahedral -> unit vector -> i16 snorm once per vertex (kept in `q`, whose positions are no longer needed), then gathered to corners
        let k = 2.0 / ((1u32 << nbits) - 1) as f32;
        let o = &rest[..2 * nv];
        for i in 0..nv {
            let (u, v) = (o[2 * i] as f32 * k - 1.0, o[2 * i + 1] as f32 * k - 1.0);
            let (mut x, mut y, z) = (u, v, 1.0 - abs(u) - abs(v));
            if z < 0.0 {
                let ox = x;
                x = (1.0 - abs(y)) * if ox >= 0.0 { 1.0 } else { -1.0 };
                y = (1.0 - abs(ox)) * if y >= 0.0 { 1.0 } else { -1.0 };
            }
            let l = 32767.0 * inv_sqrt(x * x + y * y + z * z);
            q[3 * i] = snorm(x * l) as u16; q[3 * i + 1] = snorm(y * l) as u16; q[3 * i + 2] = snorm(z * l) as u16;
        }
        for (c, &v) in t[..3 * nt].iter().enumerate() {
            let v = v as usize;
            if v >= nv { return None; }
            nc[3 * c] = q[3 * v] as i16; nc[3 * c + 1] = q[3 * v + 1] as i16; nc[3 * c + 2] = q[3 * v + 2] as i16;
        }
    } else {
        for &v in t[..3 * nt].iter() { if v as usize >= nv { return None; } }
    }
    Some(has_n)
}
#[inline(always)] fn abs(x: f32) -> f32 { f32::from_bits(x.to_bits() & 0x7fff_ffff) }
#[inline(always)] fn snorm(x: f32) -> i16 { (if x < 0.0 { x - 0.5 } else { x + 0.5 }) as i32 as i16 }
/// 1 / sqrt(x) for x in (0, 3]: bit-trick seed and three Newton steps (multiplications only: the same result on every target)
#[inline(always)] fn inv_sqrt(x: f32) -> f32 {
    let mut y = f32::from_bits(0x5f37_5a86u32.wrapping_sub(x.to_bits() >> 1));
    for _ in 0..3 { y *= 1.5 - 0.5 * x * y * y; }
    y
}

/// A part's EDGE section: `np` points as f32 xyz, `ne` edges of six u32 (first point, points, kind, face a, face b, edge id). The
/// counts are in the first 8 bytes of `src`; returns `(np, ne)` through `counts` first so the caller can size the outputs.
pub fn edge_counts(src: &[u8]) -> Option<(usize, usize)> {
    let u = |o: usize| src.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    Some((u(0)?, u(4)?))
}
pub fn decode_edges(src: &[u8], lo: &[f64; 3], hi: &[f64; 3], qbits: u32, scratch: &mut [u16], col: &mut [u32], p: &mut [f32], e: &mut [u32]) -> Option<()> {
    let (np, ne) = edge_counts(src)?;
    if qbits == 0 || qbits > 16 || scratch.len() < 3 * np || col.len() < ne || p.len() < 3 * np || e.len() < 6 * ne { return None; }
    let mut at = 8;
    at += read_columns(src.get(at..)?, np, 3, scratch)?;
    dequant(scratch, np, lo, hi, qbits, p);
    for (k, plus1) in [(1, false), (2, false), (3, true), (4, true), (5, false)] {
        at += read_deltas(src.get(at..)?, ne, plus1, col)?;
        for i in 0..ne { e[6 * i + k] = col[i]; }
    }
    let mut first = 0u32;
    for i in 0..ne { e[6 * i] = first; first = first.wrapping_add(e[6 * i + 1]); }
    Some(())
}
