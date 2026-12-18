//! Argon2d (v1.3) cache fill as used by RandomX: 1 lane, t=3, 256 MiB, salt "RandomX\x03".
//! BlaMka rounds in scalar form (oracle/fallback) and AVX2 form (default when available).
use crate::blake2b::{blake2b, blake2b_long};

pub const BLOCKS: usize = 262144;
pub const CACHE_BYTES: usize = BLOCKS * 1024;
const SALT: &[u8; 8] = b"RandomX\x03";

#[inline(always)]
fn blamka(x: u64, y: u64) -> u64 {
    x.wrapping_add(y).wrapping_add(2u64.wrapping_mul((x & 0xffff_ffff).wrapping_mul(y & 0xffff_ffff)))
}

#[inline(always)]
fn g(v: &mut [u64; 128], a: usize, b: usize, c: usize, d: usize) {
    v[a] = blamka(v[a], v[b]);
    v[d] = (v[d] ^ v[a]).rotate_right(32);
    v[c] = blamka(v[c], v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(24);
    v[a] = blamka(v[a], v[b]);
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = blamka(v[c], v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(63);
}

fn p(v: &mut [u64; 128], i: [usize; 16]) {
    g(v, i[0], i[4], i[8], i[12]);
    g(v, i[1], i[5], i[9], i[13]);
    g(v, i[2], i[6], i[10], i[14]);
    g(v, i[3], i[7], i[11], i[15]);
    g(v, i[0], i[5], i[10], i[15]);
    g(v, i[1], i[6], i[11], i[12]);
    g(v, i[2], i[7], i[8], i[13]);
    g(v, i[3], i[4], i[9], i[14]);
}

/// Permutation of one 1 KiB block (scalar).
fn permute_scalar(z: &mut [u64; 128]) {
    for i in 0..8 {
        let mut idx = [0usize; 16];
        for k in 0..16 {
            idx[k] = 16 * i + k;
        }
        p(z, idx);
    }
    for i in 0..8 {
        let mut idx = [0usize; 16];
        for k in 0..8 {
            idx[2 * k] = 2 * i + 16 * k;
            idx[2 * k + 1] = 2 * i + 16 * k + 1;
        }
        p(z, idx);
    }
}

#[cfg(target_arch = "x86_64")]
mod avx {
    use std::arch::x86_64::*;

    #[inline(always)]
    unsafe fn bm(x: __m256i, y: __m256i) -> __m256i {
        let m = _mm256_mul_epu32(x, y);
        _mm256_add_epi64(_mm256_add_epi64(x, y), _mm256_add_epi64(m, m))
    }

    #[inline(always)]
    unsafe fn gv(a: &mut __m256i, b: &mut __m256i, c: &mut __m256i, d: &mut __m256i, r24: __m256i, r16: __m256i) {
        *a = bm(*a, *b);
        *d = _mm256_shuffle_epi32(_mm256_xor_si256(*d, *a), 0xB1);
        *c = bm(*c, *d);
        *b = _mm256_shuffle_epi8(_mm256_xor_si256(*b, *c), r24);
        *a = bm(*a, *b);
        *d = _mm256_shuffle_epi8(_mm256_xor_si256(*d, *a), r16);
        *c = bm(*c, *d);
        let t = _mm256_xor_si256(*b, *c);
        *b = _mm256_or_si256(_mm256_add_epi64(t, t), _mm256_srli_epi64(t, 63));
    }

    #[inline(always)]
    unsafe fn round(a: &mut __m256i, b: &mut __m256i, c: &mut __m256i, d: &mut __m256i, r24: __m256i, r16: __m256i) {
        gv(a, b, c, d, r24, r16);
        *b = _mm256_permute4x64_epi64(*b, 0x39);
        *c = _mm256_permute4x64_epi64(*c, 0x4E);
        *d = _mm256_permute4x64_epi64(*d, 0x93);
        gv(a, b, c, d, r24, r16);
        *b = _mm256_permute4x64_epi64(*b, 0x93);
        *c = _mm256_permute4x64_epi64(*c, 0x4E);
        *d = _mm256_permute4x64_epi64(*d, 0x39);
    }

    #[target_feature(enable = "avx2")]
    pub unsafe fn permute(z: &mut [u64; 128]) {
        let r24 = _mm256_setr_epi8(3, 4, 5, 6, 7, 0, 1, 2, 11, 12, 13, 14, 15, 8, 9, 10, 3, 4, 5, 6, 7, 0, 1, 2, 11, 12, 13, 14, 15, 8, 9, 10);
        let r16 = _mm256_setr_epi8(2, 3, 4, 5, 6, 7, 0, 1, 10, 11, 12, 13, 14, 15, 8, 9, 2, 3, 4, 5, 6, 7, 0, 1, 10, 11, 12, 13, 14, 15, 8, 9);
        let zp = z.as_mut_ptr();
        for i in 0..8 {
            let q = zp.add(16 * i) as *mut __m256i;
            let (mut a, mut b, mut c, mut d) = (_mm256_loadu_si256(q), _mm256_loadu_si256(q.add(1)), _mm256_loadu_si256(q.add(2)), _mm256_loadu_si256(q.add(3)));
            round(&mut a, &mut b, &mut c, &mut d, r24, r16);
            _mm256_storeu_si256(q, a);
            _mm256_storeu_si256(q.add(1), b);
            _mm256_storeu_si256(q.add(2), c);
            _mm256_storeu_si256(q.add(3), d);
        }
        for i in 0..8 {
            let ld = |k: usize| -> __m256i {
                let lo = _mm_loadu_si128(zp.add(2 * i + 16 * k) as *const __m128i);
                let hi = _mm_loadu_si128(zp.add(2 * i + 16 * (k + 1)) as *const __m128i);
                _mm256_set_m128i(hi, lo)
            };
            let (mut a, mut b, mut c, mut d) = (ld(0), ld(2), ld(4), ld(6));
            round(&mut a, &mut b, &mut c, &mut d, r24, r16);
            for (v, k) in [(a, 0usize), (b, 2), (c, 4), (d, 6)] {
                _mm_storeu_si128(zp.add(2 * i + 16 * k) as *mut __m128i, _mm256_castsi256_si128(v));
                _mm_storeu_si128(zp.add(2 * i + 16 * (k + 1)) as *mut __m128i, _mm256_extracti128_si256(v, 1));
            }
        }
    }
}

#[inline(always)]
fn fill_block(prev: *const u64, rf: *const u64, cur: *mut u64, with_xor: bool, avx2: bool) {
    let mut r = [0u64; 128];
    let mut z = [0u64; 128];
    unsafe {
        for i in 0..128 {
            let x = *prev.add(i) ^ *rf.add(i);
            r[i] = x;
            z[i] = x;
        }
        if with_xor {
            for i in 0..128 {
                r[i] ^= *cur.add(i);
            }
        }
        #[cfg(target_arch = "x86_64")]
        if avx2 {
            avx::permute(&mut z);
        } else {
            permute_scalar(&mut z);
        }
        #[cfg(not(target_arch = "x86_64"))]
        permute_scalar(&mut z);
        for i in 0..128 {
            *cur.add(i) = r[i] ^ z[i];
        }
    }
}

/// Fill the 256 MiB cache `mem` (BLOCKS * 128 u64) for `key`.
pub fn fill_cache(key: &[u8], mem: &mut [u64], force_scalar: bool) {
    assert!(mem.len() >= BLOCKS * 128);
    let avx2 = !force_scalar && is_x86_feature_detected!("avx2");
    // H0
    let mut pre = Vec::new();
    for v in [1u32, 0, BLOCKS as u32, 3, 0x13, 0] {
        pre.extend_from_slice(&v.to_le_bytes());
    }
    pre.extend_from_slice(&(key.len() as u32).to_le_bytes());
    pre.extend_from_slice(key);
    pre.extend_from_slice(&(SALT.len() as u32).to_le_bytes());
    pre.extend_from_slice(SALT);
    pre.extend_from_slice(&0u32.to_le_bytes());
    pre.extend_from_slice(&0u32.to_le_bytes());
    let mut h0 = [0u8; 64];
    blake2b(&mut h0, &pre);
    let mut seed = [0u8; 72];
    seed[..64].copy_from_slice(&h0);
    for b in 0..2u32 {
        seed[64..68].copy_from_slice(&b.to_le_bytes());
        seed[68..72].copy_from_slice(&0u32.to_le_bytes());
        let mut blk = [0u8; 1024];
        blake2b_long(&mut blk, &seed);
        for i in 0..128 {
            mem[b as usize * 128 + i] = u64::from_le_bytes(blk[i * 8..i * 8 + 8].try_into().unwrap());
        }
    }
    let lane_len = BLOCKS;
    let seg_len = BLOCKS / 4;
    let base = mem.as_mut_ptr();
    for pass in 0..3usize {
        for slice in 0..4usize {
            let first = if pass == 0 && slice == 0 { 2 } else { 0 };
            for idx in first..seg_len {
                let cur = slice * seg_len + idx;
                let prev = if cur == 0 { lane_len - 1 } else { cur - 1 };
                let j1 = unsafe { *base.add(prev * 128) } & 0xffff_ffff;
                let ref_area: u64 = if pass == 0 {
                    if slice == 0 { idx as u64 - 1 } else { (slice * seg_len + idx) as u64 - 1 }
                } else {
                    (lane_len - seg_len + idx) as u64 - 1
                };
                let x = (j1 * j1) >> 32;
                let rel = ref_area - 1 - ((ref_area * x) >> 32);
                let start = if pass == 0 { 0 } else if slice == 3 { 0 } else { (slice + 1) * seg_len } as u64;
                let rf = ((start + rel) % lane_len as u64) as usize;
                unsafe { fill_block(base.add(prev * 128), base.add(rf * 128), base.add(cur * 128), pass > 0, avx2) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avx2_permute_matches_scalar_bit_for_bit() {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            let mut a = [0u64; 128];
            for (i, w) in a.iter_mut().enumerate() {
                *w = (i as u64).wrapping_mul(0x9e3779b97f4a7c15).wrapping_add(0xbf58476d1ce4e5b9);
            }
            let mut b = a;
            permute_scalar(&mut a);
            unsafe { avx::permute(&mut b); }
            assert_eq!(a, b, "Argon2d AVX2 permute != scalar permute");
        }
    }
}
