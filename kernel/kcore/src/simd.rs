//! Four f32 / four i32 lanes: SSE2 on x86_64, simd128 on wasm32, plain arrays elsewhere. Only operations whose result
//! is the same on every backend (IEEE add, sub, mul, min, max with non-NaN inputs, integer ops, comparisons), so a frame
//! does not depend on the target.

#[cfg(target_arch = "x86_64")]
mod imp {
    // add, sub and mul wrap one instruction each and are the call-site names on all three backends;
    // `std::ops` impls would need operator imports at every use
    #![allow(clippy::should_implement_trait)]
    use core::arch::x86_64::*;
    #[derive(Clone, Copy)]
    pub struct F4(pub __m128);
    #[derive(Clone, Copy)]
    pub struct I4(pub __m128i);
    // SAFETY (all `unsafe` below): SSE2 is part of the x86_64 baseline; loads and stores go through unaligned
    // instructions on slices of at least four elements (checked by the callers' slice indexing).
    impl F4 {
        #[inline(always)] pub fn splat(x: f32) -> F4 { unsafe { F4(_mm_set1_ps(x)) } }
        #[inline(always)] pub fn new(a: f32, b: f32, c: f32, d: f32) -> F4 { unsafe { F4(_mm_set_ps(d, c, b, a)) } }
        #[inline(always)] pub fn add(self, o: F4) -> F4 { unsafe { F4(_mm_add_ps(self.0, o.0)) } }
        #[inline(always)] pub fn sub(self, o: F4) -> F4 { unsafe { F4(_mm_sub_ps(self.0, o.0)) } }
        #[inline(always)] pub fn mul(self, o: F4) -> F4 { unsafe { F4(_mm_mul_ps(self.0, o.0)) } }
        #[inline(always)] pub fn max(self, o: F4) -> F4 { unsafe { F4(_mm_max_ps(self.0, o.0)) } }
        #[inline(always)] pub fn min(self, o: F4) -> F4 { unsafe { F4(_mm_min_ps(self.0, o.0)) } }
        /// all ones where self > o
        #[inline(always)] pub fn gt(self, o: F4) -> I4 { unsafe { I4(_mm_castps_si128(_mm_cmpgt_ps(self.0, o.0))) } }
        #[inline(always)] pub fn bits(self) -> I4 { unsafe { I4(_mm_castps_si128(self.0)) } }
        /// truncation toward zero
        #[inline(always)] pub fn to_i32(self) -> I4 { unsafe { I4(_mm_cvttps_epi32(self.0)) } }
        #[inline(always)] pub fn load(p: &[f32]) -> F4 { assert!(p.len() >= 4); unsafe { F4(_mm_loadu_ps(p.as_ptr())) } }
        /// # Safety
        /// `p` must point to four readable `f32` (no alignment needed).
        #[inline(always)] pub unsafe fn loadp(p: *const f32) -> F4 { unsafe { F4(_mm_loadu_ps(p)) } }
        /// # Safety
        /// `p` must point to four writable `f32` (no alignment needed).
        #[inline(always)] pub unsafe fn storep(self, p: *mut f32) { unsafe { _mm_storeu_ps(p, self.0) } }
        #[inline(always)] pub fn store(self, p: &mut [f32]) { assert!(p.len() >= 4); unsafe { _mm_storeu_ps(p.as_mut_ptr(), self.0) } }
        #[inline(always)] pub fn to_array(self) -> [f32; 4] { let mut o = [0.0; 4]; self.store(&mut o); o }
    }
    impl I4 {
        #[inline(always)] pub fn splat(x: i32) -> I4 { unsafe { I4(_mm_set1_epi32(x)) } }
        #[inline(always)] pub fn new(a: i32, b: i32, c: i32, d: i32) -> I4 { unsafe { I4(_mm_set_epi32(d, c, b, a)) } }
        #[inline(always)] pub fn add(self, o: I4) -> I4 { unsafe { I4(_mm_add_epi32(self.0, o.0)) } }
        #[inline(always)] pub fn sub(self, o: I4) -> I4 { unsafe { I4(_mm_sub_epi32(self.0, o.0)) } }
        #[inline(always)] pub fn or(self, o: I4) -> I4 { unsafe { I4(_mm_or_si128(self.0, o.0)) } }
        /// !self & o
        #[inline(always)] pub fn andnot(self, o: I4) -> I4 { unsafe { I4(_mm_andnot_si128(self.0, o.0)) } }
        #[inline(always)] pub fn sra31(self) -> I4 { unsafe { I4(_mm_srai_epi32::<31>(self.0)) } }
        /// true when any bit is set
        #[inline(always)] pub fn any(self) -> bool { unsafe { _mm_movemask_epi8(self.0) != 0 } }
        #[inline(always)] pub fn srl1(self) -> I4 { unsafe { I4(_mm_srli_epi32::<1>(self.0)) } }
        #[inline(always)] pub fn shl8(self) -> I4 { unsafe { I4(_mm_slli_epi32::<8>(self.0)) } }
        #[inline(always)] pub fn shl16(self) -> I4 { unsafe { I4(_mm_slli_epi32::<16>(self.0)) } }
        #[inline(always)] pub fn to_f32(self) -> F4 { unsafe { F4(_mm_cvtepi32_ps(self.0)) } }
        #[inline(always)] pub fn bits(self) -> F4 { unsafe { F4(_mm_castsi128_ps(self.0)) } }
        /// bits of `a` where self is set, else of `b`
        #[inline(always)] pub fn select(self, a: I4, b: I4) -> I4 { unsafe { I4(_mm_or_si128(_mm_and_si128(self.0, a.0), _mm_andnot_si128(self.0, b.0))) } }
        #[inline(always)] pub fn load(p: &[i32]) -> I4 { assert!(p.len() >= 4); unsafe { I4(_mm_loadu_si128(p.as_ptr() as *const __m128i)) } }
        /// # Safety
        /// `p` must point to four readable `i32` (no alignment needed).
        #[inline(always)] pub unsafe fn loadp(p: *const i32) -> I4 { unsafe { I4(_mm_loadu_si128(p as *const __m128i)) } }
        /// # Safety
        /// `p` must point to four writable `i32` (no alignment needed).
        #[inline(always)] pub unsafe fn storep(self, p: *mut i32) { unsafe { _mm_storeu_si128(p as *mut __m128i, self.0) } }
        #[inline(always)] pub fn store(self, p: &mut [i32]) { assert!(p.len() >= 4); unsafe { _mm_storeu_si128(p.as_mut_ptr() as *mut __m128i, self.0) } }
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod imp {
    // add, sub and mul wrap one instruction each and are the call-site names on all three backends;
    // `std::ops` impls would need operator imports at every use
    #![allow(clippy::should_implement_trait)]
    use core::arch::wasm32::*;
    #[derive(Clone, Copy)]
    pub struct F4(pub v128);
    #[derive(Clone, Copy)]
    pub struct I4(pub v128);
    impl F4 {
        #[inline(always)] pub fn splat(x: f32) -> F4 { F4(f32x4_splat(x)) }
        #[inline(always)] pub fn new(a: f32, b: f32, c: f32, d: f32) -> F4 { F4(f32x4(a, b, c, d)) }
        #[inline(always)] pub fn add(self, o: F4) -> F4 { F4(f32x4_add(self.0, o.0)) }
        #[inline(always)] pub fn sub(self, o: F4) -> F4 { F4(f32x4_sub(self.0, o.0)) }
        #[inline(always)] pub fn mul(self, o: F4) -> F4 { F4(f32x4_mul(self.0, o.0)) }
        #[inline(always)] pub fn max(self, o: F4) -> F4 { F4(f32x4_pmax(o.0, self.0)) }
        #[inline(always)] pub fn min(self, o: F4) -> F4 { F4(f32x4_pmin(o.0, self.0)) }
        #[inline(always)] pub fn gt(self, o: F4) -> I4 { I4(f32x4_gt(self.0, o.0)) }
        #[inline(always)] pub fn bits(self) -> I4 { I4(self.0) }
        #[inline(always)] pub fn to_i32(self) -> I4 { I4(i32x4_trunc_sat_f32x4(self.0)) }
        #[inline(always)] pub fn load(p: &[f32]) -> F4 { assert!(p.len() >= 4); unsafe { F4(v128_load(p.as_ptr() as *const v128)) } }
        /// # Safety
        /// `p` must point to four readable `f32` (no alignment needed).
        #[inline(always)] pub unsafe fn loadp(p: *const f32) -> F4 { unsafe { F4(v128_load(p as *const v128)) } }
        /// # Safety
        /// `p` must point to four writable `f32` (no alignment needed).
        #[inline(always)] pub unsafe fn storep(self, p: *mut f32) { unsafe { v128_store(p as *mut v128, self.0) } }
        #[inline(always)] pub fn store(self, p: &mut [f32]) { assert!(p.len() >= 4); unsafe { v128_store(p.as_mut_ptr() as *mut v128, self.0) } }
        #[inline(always)] pub fn to_array(self) -> [f32; 4] { let mut o = [0.0; 4]; self.store(&mut o); o }
    }
    impl I4 {
        #[inline(always)] pub fn splat(x: i32) -> I4 { I4(i32x4_splat(x)) }
        #[inline(always)] pub fn new(a: i32, b: i32, c: i32, d: i32) -> I4 { I4(i32x4(a, b, c, d)) }
        #[inline(always)] pub fn add(self, o: I4) -> I4 { I4(i32x4_add(self.0, o.0)) }
        #[inline(always)] pub fn sub(self, o: I4) -> I4 { I4(i32x4_sub(self.0, o.0)) }
        #[inline(always)] pub fn or(self, o: I4) -> I4 { I4(v128_or(self.0, o.0)) }
        #[inline(always)] pub fn andnot(self, o: I4) -> I4 { I4(v128_andnot(o.0, self.0)) }
        #[inline(always)] pub fn sra31(self) -> I4 { I4(i32x4_shr(self.0, 31)) }
        /// true when any bit is set
        #[inline(always)] pub fn any(self) -> bool { v128_any_true(self.0) }
        #[inline(always)] pub fn srl1(self) -> I4 { I4(u32x4_shr(self.0, 1)) }
        #[inline(always)] pub fn shl8(self) -> I4 { I4(i32x4_shl(self.0, 8)) }
        #[inline(always)] pub fn shl16(self) -> I4 { I4(i32x4_shl(self.0, 16)) }
        #[inline(always)] pub fn to_f32(self) -> F4 { F4(f32x4_convert_i32x4(self.0)) }
        #[inline(always)] pub fn bits(self) -> F4 { F4(self.0) }
        #[inline(always)] pub fn select(self, a: I4, b: I4) -> I4 { I4(v128_bitselect(a.0, b.0, self.0)) }
        #[inline(always)] pub fn load(p: &[i32]) -> I4 { assert!(p.len() >= 4); unsafe { I4(v128_load(p.as_ptr() as *const v128)) } }
        /// # Safety
        /// `p` must point to four readable `i32` (no alignment needed).
        #[inline(always)] pub unsafe fn loadp(p: *const i32) -> I4 { unsafe { I4(v128_load(p as *const v128)) } }
        /// # Safety
        /// `p` must point to four writable `i32` (no alignment needed).
        #[inline(always)] pub unsafe fn storep(self, p: *mut i32) { unsafe { v128_store(p as *mut v128, self.0) } }
        #[inline(always)] pub fn store(self, p: &mut [i32]) { assert!(p.len() >= 4); unsafe { v128_store(p.as_mut_ptr() as *mut v128, self.0) } }
    }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
mod imp {
    // add, sub and mul wrap one instruction each and are the call-site names on all three backends;
    // `std::ops` impls would need operator imports at every use
    #![allow(clippy::should_implement_trait)]
    #[derive(Clone, Copy)]
    pub struct F4(pub [f32; 4]);
    #[derive(Clone, Copy)]
    pub struct I4(pub [i32; 4]);
    macro_rules! zip { ($a:expr, $b:expr, |$x:ident, $y:ident| $e:expr) => {{ let (a, b) = ($a, $b); let f = |$x, $y| $e; [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]), f(a[3], b[3])] }}; }
    macro_rules! map { ($a:expr, |$x:ident| $e:expr) => {{ let a = $a; let f = |$x| $e; [f(a[0]), f(a[1]), f(a[2]), f(a[3])] }}; }
    impl F4 {
        pub fn splat(x: f32) -> F4 { F4([x; 4]) }
        pub fn new(a: f32, b: f32, c: f32, d: f32) -> F4 { F4([a, b, c, d]) }
        pub fn add(self, o: F4) -> F4 { F4(zip!(self.0, o.0, |x, y| x + y)) }
        pub fn sub(self, o: F4) -> F4 { F4(zip!(self.0, o.0, |x, y| x - y)) }
        pub fn mul(self, o: F4) -> F4 { F4(zip!(self.0, o.0, |x, y| x * y)) }
        pub fn max(self, o: F4) -> F4 { F4(zip!(self.0, o.0, |x, y| if x > y { x } else { y })) }
        pub fn min(self, o: F4) -> F4 { F4(zip!(self.0, o.0, |x, y| if x < y { x } else { y })) }
        pub fn gt(self, o: F4) -> I4 { I4(zip!(self.0, o.0, |x, y| if x > y { -1 } else { 0 })) }
        pub fn bits(self) -> I4 { I4(map!(self.0, |x| x.to_bits() as i32)) }
        pub fn to_i32(self) -> I4 { I4(map!(self.0, |x| x as i32)) }
        pub fn load(p: &[f32]) -> F4 { F4([p[0], p[1], p[2], p[3]]) }
        /// # Safety
        /// `p` must point to four readable `f32` (no alignment needed).
        pub unsafe fn loadp(p: *const f32) -> F4 { unsafe { F4([*p, *p.add(1), *p.add(2), *p.add(3)]) } }
        /// # Safety
        /// `p` must point to four writable `f32` (no alignment needed).
        pub unsafe fn storep(self, p: *mut f32) { for i in 0..4 { unsafe { *p.add(i) = self.0[i]; } } }
        pub fn store(self, p: &mut [f32]) { p[..4].copy_from_slice(&self.0) }
        pub fn to_array(self) -> [f32; 4] { self.0 }
    }
    impl I4 {
        pub fn splat(x: i32) -> I4 { I4([x; 4]) }
        pub fn new(a: i32, b: i32, c: i32, d: i32) -> I4 { I4([a, b, c, d]) }
        pub fn add(self, o: I4) -> I4 { I4(zip!(self.0, o.0, |x, y| x.wrapping_add(y))) }
        pub fn sub(self, o: I4) -> I4 { I4(zip!(self.0, o.0, |x, y| x.wrapping_sub(y))) }
        pub fn or(self, o: I4) -> I4 { I4(zip!(self.0, o.0, |x, y| x | y)) }
        pub fn andnot(self, o: I4) -> I4 { I4(zip!(self.0, o.0, |x, y| !x & y)) }
        pub fn sra31(self) -> I4 { I4(map!(self.0, |x| x >> 31)) }
        pub fn any(self) -> bool { self.0.iter().any(|&x| x != 0) }
        pub fn srl1(self) -> I4 { I4(map!(self.0, |x| ((x as u32) >> 1) as i32)) }
        pub fn shl8(self) -> I4 { I4(map!(self.0, |x| x << 8)) }
        pub fn shl16(self) -> I4 { I4(map!(self.0, |x| x << 16)) }
        pub fn to_f32(self) -> F4 { F4(map!(self.0, |x| x as f32)) }
        pub fn bits(self) -> F4 { F4(map!(self.0, |x| f32::from_bits(x as u32))) }
        pub fn select(self, a: I4, b: I4) -> I4 { let (m, a, b) = (self.0, a.0, b.0); I4([(m[0] & a[0]) | (!m[0] & b[0]), (m[1] & a[1]) | (!m[1] & b[1]), (m[2] & a[2]) | (!m[2] & b[2]), (m[3] & a[3]) | (!m[3] & b[3])]) }
        pub fn load(p: &[i32]) -> I4 { I4([p[0], p[1], p[2], p[3]]) }
        /// # Safety
        /// `p` must point to four readable `i32` (no alignment needed).
        pub unsafe fn loadp(p: *const i32) -> I4 { unsafe { I4([*p, *p.add(1), *p.add(2), *p.add(3)]) } }
        /// # Safety
        /// `p` must point to four writable `i32` (no alignment needed).
        pub unsafe fn storep(self, p: *mut i32) { for i in 0..4 { unsafe { *p.add(i) = self.0[i]; } } }
        pub fn store(self, p: &mut [i32]) { p[..4].copy_from_slice(&self.0) }
    }
}

pub use imp::{F4, I4};

impl core::ops::Add for F4 { type Output = F4; #[inline(always)] fn add(self, o: F4) -> F4 { F4::add(self, o) } }
impl core::ops::Sub for F4 { type Output = F4; #[inline(always)] fn sub(self, o: F4) -> F4 { F4::sub(self, o) } }
impl core::ops::Mul for F4 { type Output = F4; #[inline(always)] fn mul(self, o: F4) -> F4 { F4::mul(self, o) } }
impl core::ops::Add for I4 { type Output = I4; #[inline(always)] fn add(self, o: I4) -> I4 { I4::add(self, o) } }
impl core::ops::Sub for I4 { type Output = I4; #[inline(always)] fn sub(self, o: I4) -> I4 { I4::sub(self, o) } }

impl F4 {
    /// 1 / sqrt(x) for x > 0: bit-trick seed and two Newton steps (relative error below 1e-5)
    #[inline(always)]
    pub fn rsqrt(self) -> F4 {
        let x = self.max(F4::splat(1e-30));
        let h = x * F4::splat(0.5);
        let seed = I4::splat(0x5f37_5a86u32 as i32) - x.bits().srl1();
        let y = seed.bits();
        let (c, hh) = (F4::splat(1.5), h);
        let y = y * (c - hh * y * y);
        y * (c - hh * y * y)
    }
}
