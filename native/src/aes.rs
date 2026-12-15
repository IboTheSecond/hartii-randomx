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
pub fn fill_aes_1rx4(state: &mut [u8; 64], out: &mut [u8]) {
    unsafe { fill1r(state, out) }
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
pub fn fill_aes_4rx4(state: &[u8; 64], out: &mut [u8]) {
    unsafe { fill4r(state, out) }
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
pub fn hash_aes_1rx4(input: &[u8], out: &mut [u8; 64]) {
    unsafe { hash1r(input, out) }
}

#[target_feature(enable = "aes,sse2")]
unsafe fn hash1r(input: &[u8], out: &mut [u8; 64]) {
    let mut s0 = kk(&HASH_STATE[0]);
    let mut s1 = kk(&HASH_STATE[1]);
    let mut s2 = kk(&HASH_STATE[2]);
    let mut s3 = kk(&HASH_STATE[3]);
    let mut p = input.as_ptr() as *const __m128i;
    let end = p.add(input.len() / 16);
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
