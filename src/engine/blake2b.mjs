// Hartii Labs RandomX engine - BLAKE2b (RFC 7693), 32-bit pair arithmetic, no BigInt, no Node APIs.
// 64-bit words are stored as (lo, hi) Int32 pairs.

const IV = new Int32Array([
  0xf3bcc908, 0x6a09e667, 0x84caa73b, 0xbb67ae85, 0xfe94f82b, 0x3c6ef372, 0x5f1d36f1, 0xa54ff53a,
  0xade682d1, 0x510e527f, 0x2b3e6c1f, 0x9b05688c, 0xfb41bd6b, 0x1f83d9ab, 0x137e2179, 0x5be0cd19,
]);

const SIGMA = new Uint8Array([
  0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
  14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3,
  11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4,
  7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8,
  9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13,
  2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9,
  12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11,
  13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10,
  6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5,
  10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0,
  0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
  14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3,
]);

const v = new Int32Array(32);
const h = new Int32Array(16);
const m = new Int32Array(32);

function G(a, b, c, d, xi, yi) {
  // a,b,c,d: word indices*2 into v ; xi, yi: word indices*2 into m
  let al = v[a], ah = v[a + 1], bl = v[b], bh = v[b + 1];
  let cl = v[c], ch = v[c + 1], dl = v[d], dh = v[d + 1];
  let t, lo, hi;
  // a = a + b + m[x]
  t = (al >>> 0) + (bl >>> 0) + (m[xi] >>> 0);
  lo = t | 0; hi = (ah + bh + m[xi + 1] + ((t / 4294967296) | 0)) | 0; al = lo; ah = hi;
  // d = rotr32(d ^ a)
  t = dl ^ al; dl = dh ^ ah; dh = t;
  // c = c + d
  t = (cl >>> 0) + (dl >>> 0); cl = t | 0; ch = (ch + dh + ((t / 4294967296) | 0)) | 0;
  // b = rotr24(b ^ c)
  bl ^= cl; bh ^= ch;
  t = (bl >>> 24) | (bh << 8); bh = (bh >>> 24) | (bl << 8); bl = t;
  // a = a + b + m[y]
  t = (al >>> 0) + (bl >>> 0) + (m[yi] >>> 0);
  lo = t | 0; hi = (ah + bh + m[yi + 1] + ((t / 4294967296) | 0)) | 0; al = lo; ah = hi;
  // d = rotr16(d ^ a)
  dl ^= al; dh ^= ah;
  t = (dl >>> 16) | (dh << 16); dh = (dh >>> 16) | (dl << 16); dl = t;
  // c = c + d
  t = (cl >>> 0) + (dl >>> 0); cl = t | 0; ch = (ch + dh + ((t / 4294967296) | 0)) | 0;
  // b = rotr63(b ^ c) = rotl1
  bl ^= cl; bh ^= ch;
  t = (bl << 1) | (bh >>> 31); bh = (bh << 1) | (bl >>> 31); bl = t;
  v[a] = al; v[a + 1] = ah; v[b] = bl; v[b + 1] = bh;
  v[c] = cl; v[c + 1] = ch; v[d] = dl; v[d + 1] = dh;
}

function compress(counterLo, counterHi, last) {
  for (let i = 0; i < 16; i++) { v[i] = h[i]; v[16 + i] = IV[i]; }
  v[24] ^= counterLo; v[25] ^= counterHi;
  if (last) { v[28] = ~v[28]; v[29] = ~v[29]; }
  for (let r = 0; r < 12; r++) {
    const s = r * 16;
    G(0, 8, 16, 24, SIGMA[s] * 2, SIGMA[s + 1] * 2);
    G(2, 10, 18, 26, SIGMA[s + 2] * 2, SIGMA[s + 3] * 2);
    G(4, 12, 20, 28, SIGMA[s + 4] * 2, SIGMA[s + 5] * 2);
    G(6, 14, 22, 30, SIGMA[s + 6] * 2, SIGMA[s + 7] * 2);
    G(0, 10, 20, 30, SIGMA[s + 8] * 2, SIGMA[s + 9] * 2);
    G(2, 12, 22, 24, SIGMA[s + 10] * 2, SIGMA[s + 11] * 2);
    G(4, 14, 16, 26, SIGMA[s + 12] * 2, SIGMA[s + 13] * 2);
    G(6, 8, 18, 28, SIGMA[s + 14] * 2, SIGMA[s + 15] * 2);
  }
  for (let i = 0; i < 16; i++) h[i] ^= v[i] ^ v[16 + i];
}

/** One-shot BLAKE2b, no key. input: Uint8Array, outLen 1..64. Returns Uint8Array(outLen). */
export function blake2b(input, outLen = 64) {
  for (let i = 0; i < 16; i++) h[i] = IV[i];
  h[0] ^= 0x01010000 ^ outLen;
  const n = input.length;
  const mb = new Uint8Array(m.buffer);
  let off = 0;
  let counter = 0;
  while (n - off > 128) {
    mb.set(input.subarray(off, off + 128));
    off += 128; counter += 128;
    compress(counter >>> 0, Math.floor(counter / 4294967296) | 0, false);
  }
  mb.fill(0);
  mb.set(input.subarray(off, n));
  counter += n - off;
  compress(counter >>> 0, Math.floor(counter / 4294967296) | 0, true);
  const out = new Uint8Array(outLen);
  new Uint8Array(h.buffer).forEach((b, i) => { if (i < outLen) out[i] = b; });
  return out;
}

/** Argon2 variable-length hash H' (RFC 9106 section 3.3). */
export function blake2bLong(input, outLen) {
  const pre = new Uint8Array(4 + input.length);
  new DataView(pre.buffer).setUint32(0, outLen, true);
  pre.set(input, 4);
  if (outLen <= 64) return blake2b(pre, outLen);
  const out = new Uint8Array(outLen);
  let V = blake2b(pre, 64);
  out.set(V.subarray(0, 32), 0);
  let pos = 32;
  let toProduce = outLen - 32;
  while (toProduce > 64) {
    V = blake2b(V, 64);
    out.set(V.subarray(0, 32), pos);
    pos += 32; toProduce -= 32;
  }
  V = blake2b(V, toProduce);
  out.set(V, pos);
  return out;
}
