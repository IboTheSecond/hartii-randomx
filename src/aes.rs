//! AES-NI based RandomX generators and hash (AesGenerator1R, AesGenerator4R, AesHash1R).
use std::arch::x86_64::*;

pub fn has_aesni() -> bool {
    is_x86_feature_detected!("aes") && is_x86_feature_detected!("sse4.1")
}

// Constants as listed by the specification (most significant word first).
#[inline(always)]
unsafe fn k(a: u32, b: u32, c: u32, d: u32) -> __m128i {
    _mm_set_epi32(a as i32, b as i32, c as i32, d as i32)
}

const GEN1R: [[u32; 4]; 4] = [
    [0xb4f44917, 0xdbb5552b, 0x62716609, 0x6daca553],
    [0x0da1dc4e, 0x1725d378, 0x846a710d, 0x6d7caf07],
    [0x3e20e345, 0xf4c0794f, 0x9f947ec6, 0x3f1262f1],
    [0x49169154, 0x16314c88, 0xb1ba317c, 0x6aef8135],
];
const GEN4R: [[u32; 4]; 8] = [
    [0x99e5d23f, 0x2f546d2b, 0xd1833ddb, 0x6421aadd],
    [0xa5dfcde5, 0x06f79d53, 0xb6913f55, 0xb20e3450],
    [0x171c02bf, 0x0aa4679f, 0x515e7baf, 0x5c3ed904],
    [0xd8ded291, 0xcd673785, 0xe78f5d08, 0x85623763],
    [0x229effb4, 0x3d518b6d, 0xe3d6a7a6, 0xb5826f73],
    [0xb272b7d2, 0xe9024d4e, 0x9c10b3d9, 0xc7566bf3],
    [0xf63befa7, 0x2ba9660a, 0xf765a38b, 0xf273c9e7],
    [0xc0b0762d, 0x0c06d1fd, 0x915839de, 0x7a7cd609],
];
const HASH_STATE: [[u32; 4]; 4] = [
    [0xd7983aad, 0xcc82db47, 0x9fa856de, 0x92b52c0d],
    [0xace78057, 0xf59e125a, 0x15c7b798, 0x338d996e],
    [0xe8a07ce4, 0x5079506b, 0xae62c7d0, 0x6a770017],
    [0x7e994948, 0x79a10005, 0x07ad828d, 0x630a240c],
];
const HASH_XKEY0: [u32; 4] = [0x06890201, 0x90dc56bf, 0x8b24949f, 0xf6fa8389];
const HASH_XKEY1: [u32; 4] = [0xed18f99b, 0xee1043c6, 0x51f4e03c, 0x61b263d1];

#[inline(always)]
unsafe fn kk(a: &[u32; 4]) -> __m128i {
    k(a[0], a[1], a[2], a[3])
}

/// Fill `out` (multiple of 64 bytes) from `state`; `state` is advanced (AesGenerator1R).
/// Uses 256-bit VAES (YMM) on supported CPUs (Intel 12th+ Gen / AMD Zen 4+), else 4x-unrolled AES-NI.
pub fn fill_aes_1rx4(state: &mut [u8; 64], out: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("vaes") && is_x86_feature_detected!("avx2") {
            unsafe { fill1r_vaes(state, out); }
            return;
        }
    }
    unsafe { fill1r(state, out) }
}

#[target_feature(enable = "vaes,avx2,aes,sse2")]
unsafe fn fill1r_vaes(state: &mut [u8; 64], out: &mut [u8]) {
    let sp = state.as_mut_ptr() as *mut __m128i;
    let mut s0 = _mm_loadu_si128(sp);
    let mut s1 = _mm_loadu_si128(sp.add(1));
    let mut s2 = _mm_loadu_si128(sp.add(2));
    let mut s3 = _mm_loadu_si128(sp.add(3));
    let mut p = out.as_mut_ptr() as *mut __m128i;
    let end = p.add(out.len() / 16);
    // Pack even/odd lanes: s0,s2 use aesdec; s1,s3 use aesenc -> 2x YMM instructions per 64 bytes!
    let k_dec = _mm256_set_m128i(kk(&GEN1R[2]), kk(&GEN1R[0]));
    let k_enc = _mm256_set_m128i(kk(&GEN1R[3]), kk(&GEN1R[1]));
    let mut v_dec = _mm256_set_m128i(s2, s0);
    let mut v_enc = _mm256_set_m128i(s3, s1);
    while p < end {
        v_dec = _mm256_aesdec_epi128(v_dec, k_dec);
        v_enc = _mm256_aesenc_epi128(v_enc, k_enc);
        _mm_storeu_si128(p, _mm256_castsi256_si128(v_dec));
        _mm_storeu_si128(p.add(1), _mm256_castsi256_si128(v_enc));
        _mm_storeu_si128(p.add(2), _mm256_extracti128_si256(v_dec, 1));
        _mm_storeu_si128(p.add(3), _mm256_extracti128_si256(v_enc, 1));
        p = p.add(4);
    }
    s0 = _mm256_castsi256_si128(v_dec);
    s1 = _mm256_castsi256_si128(v_enc);
    s2 = _mm256_extracti128_si256(v_dec, 1);
    s3 = _mm256_extracti128_si256(v_enc, 1);
    _mm_storeu_si128(sp, s0);
    _mm_storeu_si128(sp.add(1), s1);
    _mm_storeu_si128(sp.add(2), s2);
    _mm_storeu_si128(sp.add(3), s3);
}

#[target_feature(enable = "aes,sse2")]
unsafe fn fill1r(state: &mut [u8; 64], out: &mut [u8]) {
    let key0 = kk(&GEN1R[0]);
    let key1 = kk(&GEN1R[1]);
    let key2 = kk(&GEN1R[2]);
    let key3 = kk(&GEN1R[3]);
    let sp = state.as_mut_ptr() as *mut __m128i;
    let mut s0 = _mm_loadu_si128(sp);
    let mut s1 = _mm_loadu_si128(sp.add(1));
    let mut s2 = _mm_loadu_si128(sp.add(2));
    let mut s3 = _mm_loadu_si128(sp.add(3));
    let mut p = out.as_mut_ptr() as *mut __m128i;
    let end = p.add(out.len() / 16);
    while p.add(16) <= end {
        for off in [0usize, 4, 8, 12] {
            s0 = _mm_aesdec_si128(s0, key0);
            s1 = _mm_aesenc_si128(s1, key1);
            s2 = _mm_aesdec_si128(s2, key2);
            s3 = _mm_aesenc_si128(s3, key3);
            _mm_storeu_si128(p.add(off), s0);
            _mm_storeu_si128(p.add(off + 1), s1);
            _mm_storeu_si128(p.add(off + 2), s2);
            _mm_storeu_si128(p.add(off + 3), s3);
        }
        p = p.add(16);
    }
    while p < end {
        s0 = _mm_aesdec_si128(s0, key0);
        s1 = _mm_aesenc_si128(s1, key1);
        s2 = _mm_aesdec_si128(s2, key2);
        s3 = _mm_aesenc_si128(s3, key3);
        _mm_storeu_si128(p, s0);
        _mm_storeu_si128(p.add(1), s1);
        _mm_storeu_si128(p.add(2), s2);
        _mm_storeu_si128(p.add(3), s3);
        p = p.add(4);
    }
    _mm_storeu_si128(sp, s0);
    _mm_storeu_si128(sp.add(1), s1);
    _mm_storeu_si128(sp.add(2), s2);
    _mm_storeu_si128(sp.add(3), s3);
}

/// AesGenerator4R: fill `out` from a copy of `state`.
/// Uses 256-bit VAES (YMM) dual-lane 4-round AES when supported, else 128-bit AES-NI.
pub fn fill_aes_4rx4(state: &[u8; 64], out: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("vaes") && is_x86_feature_detected!("avx2") {
            unsafe { fill4r_vaes(state, out); }
            return;
        }
    }
    unsafe { fill4r(state, out) }
}

#[target_feature(enable = "vaes,avx2,aes,sse2")]
unsafe fn fill4r_vaes(state: &[u8; 64], out: &mut [u8]) {
    let k = [
        _mm256_set_m128i(kk(&GEN4R[4]), kk(&GEN4R[0])),
        _mm256_set_m128i(kk(&GEN4R[5]), kk(&GEN4R[1])),
        _mm256_set_m128i(kk(&GEN4R[6]), kk(&GEN4R[2])),
        _mm256_set_m128i(kk(&GEN4R[7]), kk(&GEN4R[3])),
    ];
    let sp = state.as_ptr() as *const __m128i;
    let s0 = _mm_loadu_si128(sp);
    let s1 = _mm_loadu_si128(sp.add(1));
    let s2 = _mm_loadu_si128(sp.add(2));
    let s3 = _mm_loadu_si128(sp.add(3));
    let mut v_dec = _mm256_set_m128i(s2, s0);
    let mut v_enc = _mm256_set_m128i(s3, s1);
    let mut p = out.as_mut_ptr() as *mut __m128i;
    let end = p.add(out.len() / 16);
    while p < end {
        for r in 0..4 {
            v_dec = _mm256_aesdec_epi128(v_dec, k[r]);
            v_enc = _mm256_aesenc_epi128(v_enc, k[r]);
        }
        _mm_storeu_si128(p, _mm256_castsi256_si128(v_dec));
        _mm_storeu_si128(p.add(1), _mm256_castsi256_si128(v_enc));
        _mm_storeu_si128(p.add(2), _mm256_extracti128_si256(v_dec, 1));
        _mm_storeu_si128(p.add(3), _mm256_extracti128_si256(v_enc, 1));
        p = p.add(4);
    }
}

#[target_feature(enable = "aes,sse2")]
unsafe fn fill4r(state: &[u8; 64], out: &mut [u8]) {
    let mut key = [_mm_setzero_si128(); 8];
    for i in 0..8 {
        key[i] = kk(&GEN4R[i]);
    }
    let sp = state.as_ptr() as *const __m128i;
    let mut s0 = _mm_loadu_si128(sp);
    let mut s1 = _mm_loadu_si128(sp.add(1));
    let mut s2 = _mm_loadu_si128(sp.add(2));
    let mut s3 = _mm_loadu_si128(sp.add(3));
    let mut p = out.as_mut_ptr() as *mut __m128i;
    let end = p.add(out.len() / 16);
    while p < end {
        for r in 0..4 {
            s0 = _mm_aesdec_si128(s0, key[r]);
            s1 = _mm_aesenc_si128(s1, key[r]);
            s2 = _mm_aesdec_si128(s2, key[r + 4]);
            s3 = _mm_aesenc_si128(s3, key[r + 4]);
        }
        _mm_storeu_si128(p, s0);
        _mm_storeu_si128(p.add(1), s1);
        _mm_storeu_si128(p.add(2), s2);
        _mm_storeu_si128(p.add(3), s3);
        p = p.add(4);
    }
}

/// AesHash1R over `input` (multiple of 64 bytes) -> 64 bytes.
/// Uses 256-bit VAES (YMM) + L1 software prefetching when supported, else 4x-unrolled prefetched AES-NI.
pub fn hash_aes_1rx4(input: &[u8], out: &mut [u8; 64]) {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("vaes") && is_x86_feature_detected!("avx2") {
            unsafe { hash1r_vaes(input, out); }
            return;
        }
    }
    unsafe { hash1r(input, out) }
}

#[target_feature(enable = "vaes,avx2,aes,sse2")]
unsafe fn hash1r_vaes(input: &[u8], out: &mut [u8; 64]) {
    let mut v_enc = _mm256_set_m128i(kk(&HASH_STATE[2]), kk(&HASH_STATE[0]));
    let mut v_dec = _mm256_set_m128i(kk(&HASH_STATE[3]), kk(&HASH_STATE[1]));
    let n = input.len() / 16;
    let mut p = input.as_ptr() as *const __m128i;
    let end = p.add(n);
    let pf_limit = if n > 32 { p.add(n - 32) } else { p };
    while p < end {
        if p < pf_limit {
            _mm_prefetch(p.add(32) as *const i8, _MM_HINT_T0);
        }
        let d_enc = _mm256_set_m128i(_mm_loadu_si128(p.add(2)), _mm_loadu_si128(p));
        let d_dec = _mm256_set_m128i(_mm_loadu_si128(p.add(3)), _mm_loadu_si128(p.add(1)));
        v_enc = _mm256_aesenc_epi128(v_enc, d_enc);
        v_dec = _mm256_aesdec_epi128(v_dec, d_dec);
        p = p.add(4);
    }
    for xk in [&HASH_XKEY0, &HASH_XKEY1] {
        let x = kk(xk);
        let vx = _mm256_set_m128i(x, x);
        v_enc = _mm256_aesenc_epi128(v_enc, vx);
        v_dec = _mm256_aesdec_epi128(v_dec, vx);
    }
    let op = out.as_mut_ptr() as *mut __m128i;
    _mm_storeu_si128(op, _mm256_castsi256_si128(v_enc));
    _mm_storeu_si128(op.add(1), _mm256_castsi256_si128(v_dec));
    _mm_storeu_si128(op.add(2), _mm256_extracti128_si256(v_enc, 1));
    _mm_storeu_si128(op.add(3), _mm256_extracti128_si256(v_dec, 1));
}

#[target_feature(enable = "aes,sse2")]
unsafe fn hash1r(input: &[u8], out: &mut [u8; 64]) {
    let mut s0 = kk(&HASH_STATE[0]);
    let mut s1 = kk(&HASH_STATE[1]);
    let mut s2 = kk(&HASH_STATE[2]);
    let mut s3 = kk(&HASH_STATE[3]);
    let n = input.len() / 16;
    let mut p = input.as_ptr() as *const __m128i;
    let end = p.add(n);
    let pf_limit = if n > 32 { p.add(n - 32) } else { p };
    while p.add(16) <= end {
        if p < pf_limit {
            _mm_prefetch(p.add(32) as *const i8, _MM_HINT_T0);
        }
        for off in [0usize, 4, 8, 12] {
            s0 = _mm_aesenc_si128(s0, _mm_loadu_si128(p.add(off)));
            s1 = _mm_aesdec_si128(s1, _mm_loadu_si128(p.add(off + 1)));
            s2 = _mm_aesenc_si128(s2, _mm_loadu_si128(p.add(off + 2)));
            s3 = _mm_aesdec_si128(s3, _mm_loadu_si128(p.add(off + 3)));
        }
        p = p.add(16);
    }
    while p < end {
        s0 = _mm_aesenc_si128(s0, _mm_loadu_si128(p));
        s1 = _mm_aesdec_si128(s1, _mm_loadu_si128(p.add(1)));
        s2 = _mm_aesenc_si128(s2, _mm_loadu_si128(p.add(2)));
        s3 = _mm_aesdec_si128(s3, _mm_loadu_si128(p.add(3)));
        p = p.add(4);
    }
    for xk in [&HASH_XKEY0, &HASH_XKEY1] {
        let x = kk(xk);
        s0 = _mm_aesenc_si128(s0, x);
        s1 = _mm_aesdec_si128(s1, x);
        s2 = _mm_aesenc_si128(s2, x);
        s3 = _mm_aesdec_si128(s3, x);
    }
    let op = out.as_mut_ptr() as *mut __m128i;
    _mm_storeu_si128(op, s0);
    _mm_storeu_si128(op.add(1), s1);
    _mm_storeu_si128(op.add(2), s2);
    _mm_storeu_si128(op.add(3), s3);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vectors::{hex, unhex, AES1R_IN_HEX, AES1R_OUT_HEX};

    #[test]
    fn official_aes_generator_1r_vector() {
        if !has_aesni() { return; }
        let mut init = [0u8; 64];
        init[..32].copy_from_slice(&unhex(AES1R_IN_HEX));

        let mut st_sse = init;
        let mut out_sse = [0u8; 64];
        unsafe { fill1r(&mut st_sse, &mut out_sse); }
        assert_eq!(hex(&out_sse[..32]), AES1R_OUT_HEX, "SSE fill1r official vector mismatch");
        assert_eq!(hex(&st_sse[..32]), AES1R_OUT_HEX, "SSE fill1r state mismatch");

        let mut st_disp = init;
        let mut out_disp = [0u8; 64];
        fill_aes_1rx4(&mut st_disp, &mut out_disp);
        assert_eq!(out_disp, out_sse, "dispatched fill_aes_1rx4 != SSE fill1r");
        assert_eq!(st_disp, st_sse, "dispatched state != SSE state");
    }

    #[test]
    fn vaes_matches_sse_aesni_bit_for_bit() {
        if !has_aesni() { return; }
        let mut seed_st = [0u8; 64];
        for (i, b) in seed_st.iter_mut().enumerate() { *b = (i as u8).wrapping_mul(37).wrapping_add(11); }

        for len in [64usize, 192, 2176, 4096] {
            let mut st_a = seed_st;
            let mut st_b = seed_st;
            let mut buf_a = vec![0u8; len];
            let mut buf_b = vec![0u8; len];
            unsafe { fill1r(&mut st_a, &mut buf_a); }
            fill_aes_1rx4(&mut st_b, &mut buf_b);
            assert_eq!(st_a, st_b, "fill1r state mismatch at len={}", len);
            assert_eq!(buf_a, buf_b, "fill1r output mismatch at len={}", len);

            let mut h_a = [0u8; 64];
            let mut h_b = [0u8; 64];
            unsafe { hash1r(&buf_a, &mut h_a); }
            hash_aes_1rx4(&buf_a, &mut h_b);
            assert_eq!(h_a, h_b, "hash1r output mismatch at len={}", len);

            let mut p4_a = vec![0u8; len];
            let mut p4_b = vec![0u8; len];
            unsafe { fill4r(&st_a, &mut p4_a); }
            fill_aes_4rx4(&st_a, &mut p4_b);
            assert_eq!(p4_a, p4_b, "fill4r output mismatch at len={}", len);
        }
    }
}
