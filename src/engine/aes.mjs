// Hartii Labs RandomX engine - software AES rounds and the RandomX AES generators/hash.
// States are Int32Array words (4 words = one 128-bit lane, little-endian). No Node APIs.

// ---- S-box and tables generated from the AES definition (no copied tables) ----
const SBOX = new Uint8Array(256), INV = new Uint8Array(256);
(function () {
  let p = 1, q = 1;
  do {
    p = (p ^ (p << 1) ^ ((p & 0x80) ? 0x11b : 0)) & 0xff;
    q ^= q << 1; q ^= q << 2; q ^= q << 4; q &= 0xff;
    if (q & 0x80) q ^= 0x09;
    const rot = (x, n) => ((x << n) | (x >>> (8 - n))) & 0xff;
    const x = q ^ rot(q, 1) ^ rot(q, 2) ^ rot(q, 3) ^ rot(q, 4);
    SBOX[p] = x ^ 0x63;
  } while (p !== 1);
  SBOX[0] = 0x63;
  for (let i = 0; i < 256; i++) INV[SBOX[i]] = i;
})();
function gmul(a, b) {
  let r = 0;
  while (b) { if (b & 1) r ^= a; a = ((a << 1) ^ ((a & 0x80) ? 0x11b : 0)) & 0xff; b >>= 1; }
  return r;
}
const word = (b0, b1, b2, b3) => (b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)) | 0;
const Te0 = new Int32Array(256), Te1 = new Int32Array(256), Te2 = new Int32Array(256), Te3 = new Int32Array(256);
const Td0 = new Int32Array(256), Td1 = new Int32Array(256), Td2 = new Int32Array(256), Td3 = new Int32Array(256);
for (let x = 0; x < 256; x++) {
  const s = SBOX[x], s2 = gmul(s, 2), s3 = gmul(s, 3);
  Te0[x] = word(s2, s, s, s3); Te1[x] = word(s3, s2, s, s); Te2[x] = word(s, s3, s2, s); Te3[x] = word(s, s, s3, s2);
  const t = INV[x];
  const m9 = gmul(t, 9), m11 = gmul(t, 11), m13 = gmul(t, 13), m14 = gmul(t, 14);
  Td0[x] = word(m14, m9, m13, m11); Td1[x] = word(m11, m14, m9, m13); Td2[x] = word(m13, m11, m14, m9); Td3[x] = word(m9, m13, m11, m14);
}

// ---- constants (the reference lists words high->low; stored here low->high) ----
const K = (a, b, c, d) => [d | 0, c | 0, b | 0, a | 0];
const HASH_STATE = [
  K(0xd7983aad, 0xcc82db47, 0x9fa856de, 0x92b52c0d), K(0xace78057, 0xf59e125a, 0x15c7b798, 0x338d996e),
  K(0xe8a07ce4, 0x5079506b, 0xae62c7d0, 0x6a770017), K(0x7e994948, 0x79a10005, 0x07ad828d, 0x630a240c),
];
const HASH_XKEY0 = K(0x06890201, 0x90dc56bf, 0x8b24949f, 0xf6fa8389);
const HASH_XKEY1 = K(0xed18f99b, 0xee1043c6, 0x51f4e03c, 0x61b263d1);
const GEN1R = [
  K(0xb4f44917, 0xdbb5552b, 0x62716609, 0x6daca553), K(0x0da1dc4e, 0x1725d378, 0x846a710d, 0x6d7caf07),
  K(0x3e20e345, 0xf4c0794f, 0x9f947ec6, 0x3f1262f1), K(0x49169154, 0x16314c88, 0xb1ba317c, 0x6aef8135),
];
const GEN4R = [
  K(0x99e5d23f, 0x2f546d2b, 0xd1833ddb, 0x6421aadd), K(0xa5dfcde5, 0x06f79d53, 0xb6913f55, 0xb20e3450),
  K(0x171c02bf, 0x0aa4679f, 0x515e7baf, 0x5c3ed904), K(0xd8ded291, 0xcd673785, 0xe78f5d08, 0x85623763),
  K(0x229effb4, 0x3d518b6d, 0xe3d6a7a6, 0xb5826f73), K(0xb272b7d2, 0xe9024d4e, 0x9c10b3d9, 0xc7566bf3),
  K(0xf63befa7, 0x2ba9660a, 0xf765a38b, 0xf273c9e7), K(0xc0b0762d, 0x0c06d1fd, 0x915839de, 0x7a7cd609),
];

// One AES round on state words s[o..o+3] with key words k[0..3]; result written back in place.
function aesenc(s, o, k) {
  const s0 = s[o], s1 = s[o + 1], s2 = s[o + 2], s3 = s[o + 3];
  s[o] = Te0[s0 & 255] ^ Te1[(s1 >>> 8) & 255] ^ Te2[(s2 >>> 16) & 255] ^ Te3[s3 >>> 24] ^ k[0];
  s[o + 1] = Te0[s1 & 255] ^ Te1[(s2 >>> 8) & 255] ^ Te2[(s3 >>> 16) & 255] ^ Te3[s0 >>> 24] ^ k[1];
  s[o + 2] = Te0[s2 & 255] ^ Te1[(s3 >>> 8) & 255] ^ Te2[(s0 >>> 16) & 255] ^ Te3[s1 >>> 24] ^ k[2];
  s[o + 3] = Te0[s3 & 255] ^ Te1[(s0 >>> 8) & 255] ^ Te2[(s1 >>> 16) & 255] ^ Te3[s2 >>> 24] ^ k[3];
}
function aesdec(s, o, k) {
  const s0 = s[o], s1 = s[o + 1], s2 = s[o + 2], s3 = s[o + 3];
  s[o] = Td0[s0 & 255] ^ Td1[(s3 >>> 8) & 255] ^ Td2[(s2 >>> 16) & 255] ^ Td3[s1 >>> 24] ^ k[0];
  s[o + 1] = Td0[s1 & 255] ^ Td1[(s0 >>> 8) & 255] ^ Td2[(s3 >>> 16) & 255] ^ Td3[s2 >>> 24] ^ k[1];
  s[o + 2] = Td0[s2 & 255] ^ Td1[(s1 >>> 8) & 255] ^ Td2[(s0 >>> 16) & 255] ^ Td3[s3 >>> 24] ^ k[2];
  s[o + 3] = Td0[s3 & 255] ^ Td1[(s2 >>> 8) & 255] ^ Td2[(s1 >>> 16) & 255] ^ Td3[s0 >>> 24] ^ k[3];
}

/** Fill `out` (Int32Array view, byteLen bytes from word offset outOff) from 64-byte `state` (Int32Array(16)); state is advanced. */
export function fillAes1Rx4(state, out, outOff, byteLen) {
  const end = outOff + (byteLen >> 2);
  for (let p = outOff; p < end; p += 16) {
    aesdec(state, 0, GEN1R[0]); aesenc(state, 4, GEN1R[1]); aesdec(state, 8, GEN1R[2]); aesenc(state, 12, GEN1R[3]);
    for (let i = 0; i < 16; i++) out[p + i] = state[i];
  }
}

/** Same as fillAes1Rx4 but the 4R generator; state is NOT written back (a local copy is used). */
export function fillAes4Rx4(stateIn, out, outOff, byteLen) {
  const state = Int32Array.from(stateIn);
  const end = outOff + (byteLen >> 2);
  for (let p = outOff; p < end; p += 16) {
    aesdec(state, 0, GEN4R[0]); aesenc(state, 4, GEN4R[0]); aesdec(state, 8, GEN4R[4]); aesenc(state, 12, GEN4R[4]);
    aesdec(state, 0, GEN4R[1]); aesenc(state, 4, GEN4R[1]); aesdec(state, 8, GEN4R[5]); aesenc(state, 12, GEN4R[5]);
    aesdec(state, 0, GEN4R[2]); aesenc(state, 4, GEN4R[2]); aesdec(state, 8, GEN4R[6]); aesenc(state, 12, GEN4R[6]);
    aesdec(state, 0, GEN4R[3]); aesenc(state, 4, GEN4R[3]); aesdec(state, 8, GEN4R[7]); aesenc(state, 12, GEN4R[7]);
    for (let i = 0; i < 16; i++) out[p + i] = state[i];
  }
}

/** 64-byte hash of `byteLen` bytes of `input` (Int32Array view); result in out[0..16). */
export function hashAes1Rx4(input, inOff, byteLen, out) {
  const s = new Int32Array(16);
  for (let l = 0; l < 4; l++) for (let i = 0; i < 4; i++) s[l * 4 + i] = HASH_STATE[l][i];
  const end = inOff + (byteLen >> 2);
  for (let p = inOff; p < end; p += 16) {
    // in-place round: key = input words
    aesencKey(s, 0, input, p, true); aesencKey(s, 4, input, p + 4, false);
    aesencKey(s, 8, input, p + 8, true); aesencKey(s, 12, input, p + 12, false);
  }
  for (const xk of [HASH_XKEY0, HASH_XKEY1]) {
    aesenc(s, 0, xk); aesdec(s, 4, xk); aesenc(s, 8, xk); aesdec(s, 12, xk);
  }
  for (let i = 0; i < 16; i++) out[i] = s[i];
}
const tmpKey = new Int32Array(4);
function aesencKey(s, o, input, p, enc) {
  tmpKey[0] = input[p]; tmpKey[1] = input[p + 1]; tmpKey[2] = input[p + 2]; tmpKey[3] = input[p + 3];
  if (enc) aesenc(s, o, tmpKey); else aesdec(s, o, tmpKey);
}

// Tables and constants, shared with the WebAssembly runtime (src/wasm).
export { Te0, Te1, Te2, Te3, Td0, Td1, Td2, Td3, GEN1R, GEN4R, HASH_STATE, HASH_XKEY0, HASH_XKEY1 };
