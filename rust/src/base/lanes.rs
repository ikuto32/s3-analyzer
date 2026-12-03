//! Four `f32` sums taken side by side. Each lane adds its terms in the order a plain loop over one
//! sum would, so a lane's result is the same, bit for bit, as that loop's: the speed comes from
//! taking several sums (a template at four columns, four units of a network) in one pass, never
//! from reordering one sum. SSE on x86-64 (always there), SIMD128 in the browser build (the wasm is
//! built with it), plain arrays elsewhere. Multiplications and additions stay separate (no fused
//! multiply-add), as in the scalar code.

#[cfg(target_arch = "x86_64")]
mod imp {
    use std::arch::x86_64::*;

    #[derive(Clone, Copy)]
    pub struct F4(__m128);

    impl F4 {
        #[inline(always)]
        pub fn zero() -> F4 {
            // SAFETY: SSE is part of every x86-64 target
            F4(unsafe { _mm_setzero_ps() })
        }
        #[inline(always)]
        pub fn splat(v: f32) -> F4 {
            F4(unsafe { _mm_set1_ps(v) })
        }
        #[inline(always)]
        pub fn new(v: [f32; 4]) -> F4 {
            F4(unsafe { _mm_loadu_ps(v.as_ptr()) })
        }
        /// `s[0..4]`
        #[inline(always)]
        pub fn load(s: &[f32]) -> F4 {
            assert!(s.len() >= 4);
            // SAFETY: four floats are there (checked above); unaligned loads are allowed
            F4(unsafe { _mm_loadu_ps(s.as_ptr()) })
        }
        #[inline(always)]
        pub fn add(self, o: F4) -> F4 {
            F4(unsafe { _mm_add_ps(self.0, o.0) })
        }
        #[inline(always)]
        pub fn mul(self, o: F4) -> F4 {
            F4(unsafe { _mm_mul_ps(self.0, o.0) })
        }
        #[inline(always)]
        pub fn sub(self, o: F4) -> F4 {
            F4(unsafe { _mm_sub_ps(self.0, o.0) })
        }
        /// |x| (the sign bit cleared, as `f32::abs`)
        #[inline(always)]
        pub fn abs(self) -> F4 {
            F4(unsafe { _mm_andnot_ps(_mm_set1_ps(-0.0), self.0) })
        }
        #[inline(always)]
        pub fn to_array(self) -> [f32; 4] {
            let mut out = [0f32; 4];
            // SAFETY: `out` holds four floats
            unsafe { _mm_storeu_ps(out.as_mut_ptr(), self.0) };
            out
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod imp {
    use std::arch::wasm32::*;

    #[derive(Clone, Copy)]
    pub struct F4(v128);

    impl F4 {
        #[inline(always)]
        pub fn zero() -> F4 {
            F4(f32x4_splat(0.0))
        }
        #[inline(always)]
        pub fn splat(v: f32) -> F4 {
            F4(f32x4_splat(v))
        }
        #[inline(always)]
        pub fn new(v: [f32; 4]) -> F4 {
            F4(f32x4(v[0], v[1], v[2], v[3]))
        }
        /// `s[0..4]`
        #[inline(always)]
        pub fn load(s: &[f32]) -> F4 {
            assert!(s.len() >= 4);
            // SAFETY: four floats are there (checked above); wasm loads need no alignment
            F4(unsafe { v128_load(s.as_ptr() as *const v128) })
        }
        #[inline(always)]
        pub fn add(self, o: F4) -> F4 {
            F4(f32x4_add(self.0, o.0))
        }
        #[inline(always)]
        pub fn mul(self, o: F4) -> F4 {
            F4(f32x4_mul(self.0, o.0))
        }
        #[inline(always)]
        pub fn sub(self, o: F4) -> F4 {
            F4(f32x4_sub(self.0, o.0))
        }
        /// |x| (the sign bit cleared, as `f32::abs`)
        #[inline(always)]
        pub fn abs(self) -> F4 {
            F4(f32x4_abs(self.0))
        }
        #[inline(always)]
        pub fn to_array(self) -> [f32; 4] {
            [f32x4_extract_lane::<0>(self.0), f32x4_extract_lane::<1>(self.0), f32x4_extract_lane::<2>(self.0), f32x4_extract_lane::<3>(self.0)]
        }
    }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
mod imp {
    #[derive(Clone, Copy)]
    pub struct F4([f32; 4]);

    impl F4 {
        #[inline(always)]
        pub fn zero() -> F4 {
            F4([0.0; 4])
        }
        #[inline(always)]
        pub fn splat(v: f32) -> F4 {
            F4([v; 4])
        }
        #[inline(always)]
        pub fn new(v: [f32; 4]) -> F4 {
            F4(v)
        }
        /// `s[0..4]`
        #[inline(always)]
        pub fn load(s: &[f32]) -> F4 {
            F4([s[0], s[1], s[2], s[3]])
        }
        #[inline(always)]
        pub fn add(self, o: F4) -> F4 {
            F4([self.0[0] + o.0[0], self.0[1] + o.0[1], self.0[2] + o.0[2], self.0[3] + o.0[3]])
        }
        #[inline(always)]
        pub fn mul(self, o: F4) -> F4 {
            F4([self.0[0] * o.0[0], self.0[1] * o.0[1], self.0[2] * o.0[2], self.0[3] * o.0[3]])
        }
        #[inline(always)]
        pub fn sub(self, o: F4) -> F4 {
            F4([self.0[0] - o.0[0], self.0[1] - o.0[1], self.0[2] - o.0[2], self.0[3] - o.0[3]])
        }
        /// |x| (the sign bit cleared, as `f32::abs`)
        #[inline(always)]
        pub fn abs(self) -> F4 {
            F4([self.0[0].abs(), self.0[1].abs(), self.0[2].abs(), self.0[3].abs()])
        }
        #[inline(always)]
        pub fn to_array(self) -> [f32; 4] {
            self.0
        }
    }
}

pub use imp::F4;

#[cfg(test)]
mod tests {
    use super::F4;

    /// Lanes give exactly what one sum at a time gives (the terms are chosen to round differently
    /// in a different order).
    #[test]
    fn lanes_match_plain_sums() {
        let a: Vec<f32> = (0..103).map(|i| ((i * 37 % 101) as f32 / 7.0).sin() * 1e3 + 0.1).collect();
        let z: Vec<f32> = (0..100).map(|i| ((i * 13 % 97) as f32 / 3.0).cos() * 1e-2).collect();
        let mut acc = F4::zero();
        for i in 0..100 {
            acc = acc.add(F4::load(&a[i..]).mul(F4::splat(z[i])));
        }
        let got = acc.to_array();
        for k in 0..4 {
            let mut s = 0f32;
            for i in 0..100 {
                s += a[i + k] * z[i];
            }
            assert_eq!(got[k].to_bits(), s.to_bits(), "lane {k}");
        }
    }
}
