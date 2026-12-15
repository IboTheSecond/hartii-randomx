// Hartii Labs RandomX engine - Argon2d (v1.3) cache filling, as used by RandomX (1 lane, t=3, 256 MiB).
// Memory is an Int32Array of (blocks * 256) words; each 64-bit word is a (lo, hi) pair.
import { blake2b, blake2bLong } from './blake2b.mjs';

let HI = 0;
// 32x32 -> 64 unsigned multiply. Returns low word, sets HI.
function umul(a, b) {
  const a0 = a & 0xffff, a1 = a >>> 16, b0 = b & 0xffff, b1 = b >>> 16;
  const p00 = Math.imul(a0, b0), p01 = Math.imul(a0, b1), p10 = Math.imul(a1, b0), p11 = Math.imul(a1, b1);
  const mid = (p00 >>> 16) + (p01 & 0xffff) + (p10 & 0xffff);
  HI = (p11 + (p01 >>> 16) + (p10 >>> 16) + (mid >>> 16)) | 0;
  return (p00 & 0xffff) | (mid << 16);
}

// BlaMka mix: x = x + y + 2*lo(x)*lo(y), written into Z at index ia (word index).
function G(Z, ia, ib, ic, id) {
  let al = Z[ia], ah = Z[ia + 1], bl = Z[ib], bh = Z[ib + 1];
  let cl = Z[ic], ch = Z[ic + 1], dl = Z[id], dh = Z[id + 1];
  let t, pl, ph, p2l, p2h;
  // a = fBlaMka(a, b)
  pl = umul(al, bl); ph = HI; p2l = pl << 1; p2h = (ph << 1) | (pl >>> 31);
  t = (al >>> 0) + (bl >>> 0) + (p2l >>> 0);
  ah = (ah + bh + p2h + ((t / 4294967296) | 0)) | 0; al = t | 0;
  // d = rotr32(d ^ a)
  t = dl ^ al; dl = dh ^ ah; dh = t;
  // c = fBlaMka(c, d)
  pl = umul(cl, dl); ph = HI; p2l = pl << 1; p2h = (ph << 1) | (pl >>> 31);
  t = (cl >>> 0) + (dl >>> 0) + (p2l >>> 0);
  ch = (ch + dh + p2h + ((t / 4294967296) | 0)) | 0; cl = t | 0;
  // b = rotr24(b ^ c)
  bl ^= cl; bh ^= ch;
  t = (bl >>> 24) | (bh << 8); bh = (bh >>> 24) | (bl << 8); bl = t;
  // a = fBlaMka(a, b)
  pl = umul(al, bl); ph = HI; p2l = pl << 1; p2h = (ph << 1) | (pl >>> 31);
  t = (al >>> 0) + (bl >>> 0) + (p2l >>> 0);
  ah = (ah + bh + p2h + ((t / 4294967296) | 0)) | 0; al = t | 0;
  // d = rotr16(d ^ a)
  dl ^= al; dh ^= ah;
  t = (dl >>> 16) | (dh << 16); dh = (dh >>> 16) | (dl << 16); dl = t;
  // c = fBlaMka(c, d)
  pl = umul(cl, dl); ph = HI; p2l = pl << 1; p2h = (ph << 1) | (pl >>> 31);
  t = (cl >>> 0) + (dl >>> 0) + (p2l >>> 0);
  ch = (ch + dh + p2h + ((t / 4294967296) | 0)) | 0; cl = t | 0;
  // b = rotr63(b ^ c)
  bl ^= cl; bh ^= ch;
  t = (bl << 1) | (bh >>> 31); bh = (bh << 1) | (bl >>> 31); bl = t;
  Z[ia] = al; Z[ia + 1] = ah; Z[ib] = bl; Z[ib + 1] = bh;
  Z[ic] = cl; Z[ic + 1] = ch; Z[id] = dl; Z[id + 1] = dh;
}

function P(Z, T, o) {
  G(Z, T[o], T[o + 4], T[o + 8], T[o + 12]);
  G(Z, T[o + 1], T[o + 5], T[o + 9], T[o + 13]);
  G(Z, T[o + 2], T[o + 6], T[o + 10], T[o + 14]);
  G(Z, T[o + 3], T[o + 7], T[o + 11], T[o + 15]);
  G(Z, T[o], T[o + 5], T[o + 10], T[o + 15]);
  G(Z, T[o + 1], T[o + 6], T[o + 11], T[o + 12]);
  G(Z, T[o + 2], T[o + 7], T[o + 8], T[o + 13]);
  G(Z, T[o + 3], T[o + 4], T[o + 9], T[o + 14]);
}

const ROWS = new Int32Array(8 * 16);
const COLS = new Int32Array(8 * 16);
for (let i = 0; i < 8; i++) {
  for (let k = 0; k < 16; k++) ROWS[i * 16 + k] = 2 * (16 * i + k);
  for (let k = 0; k < 8; k++) {
    COLS[i * 16 + 2 * k] = 2 * (2 * i + 16 * k);
    COLS[i * 16 + 2 * k + 1] = 2 * (2 * i + 16 * k + 1);
  }
}

const R = new Int32Array(256);
const Z = new Int32Array(256);

function fillBlock(mem, prevOff, refOff, curOff, withXor) {
  for (let i = 0; i < 256; i++) { const x = mem[prevOff + i] ^ mem[refOff + i]; R[i] = x; Z[i] = x; }
  if (withXor) for (let i = 0; i < 256; i++) R[i] ^= mem[curOff + i];
  for (let i = 0; i < 8; i++) P(Z, ROWS, i * 16);
  for (let i = 0; i < 8; i++) P(Z, COLS, i * 16);
  for (let i = 0; i < 256; i++) mem[curOff + i] = R[i] ^ Z[i];
}

export const ARGON_MEMORY_BLOCKS = 262144;
const SALT = new Uint8Array([0x52, 0x61, 0x6e, 0x64, 0x6f, 0x6d, 0x58, 0x03]); // "RandomX\x03"

/** Fill `mem` (Int32Array, 262144*256 words) with the RandomX cache for `key` (Uint8Array). */
/** First half of the cache fill: H0 and the first two blocks (written to mem words 0..511). */
export function argon2dSeedBlocks(key, mem) {
  const T_COST = 3, LANES = 1, M = ARGON_MEMORY_BLOCKS;
  // H0
  const pre = new Uint8Array(10 * 4 + key.length + SALT.length);
  const dv = new DataView(pre.buffer);
  let o = 0;
  const u32 = (x) => { dv.setUint32(o, x, true); o += 4; };
  u32(LANES); u32(0); u32(M); u32(T_COST); u32(0x13); u32(0);
  u32(key.length); pre.set(key, o); o += key.length;
  u32(SALT.length); pre.set(SALT, o); o += SALT.length;
  u32(0); u32(0);
  const H0 = blake2b(pre.subarray(0, o), 64);
  const seed = new Uint8Array(72);
  seed.set(H0);
  for (let b = 0; b < 2; b++) {
    new DataView(seed.buffer).setUint32(64, b, true);
    new DataView(seed.buffer).setUint32(68, 0, true);
    const blk = blake2bLong(seed, 1024);
    mem.set(new Int32Array(blk.buffer, blk.byteOffset, 256), b * 256);
  }
}

export function argon2dFillCache(key, mem, onProgress) {
  const T_COST = 3, M = ARGON_MEMORY_BLOCKS;
  argon2dSeedBlocks(key, mem);
  const laneLen = M, segLen = M / 4;
  for (let pass = 0; pass < T_COST; pass++) {
    for (let slice = 0; slice < 4; slice++) {
      for (let idx = (pass === 0 && slice === 0) ? 2 : 0; idx < segLen; idx++) {
        const cur = slice * segLen + idx;
        const prev = cur === 0 ? laneLen - 1 : cur - 1;
        const J1 = mem[prev * 256] >>> 0;
        let refArea;
        if (pass === 0) refArea = slice === 0 ? idx - 1 : slice * segLen + idx - 1;
        else refArea = laneLen - segLen + idx - 1;
        umul(J1, J1);
        const x = HI >>> 0;
        const rel = refArea - 1 - Math.floor((refArea * x) / 4294967296);
        const start = pass === 0 ? 0 : (slice === 3 ? 0 : (slice + 1) * segLen);
        const ref = (start + rel) % laneLen;
        fillBlock(mem, prev * 256, ref * 256, cur * 256, pass > 0);
      }
      if (onProgress) onProgress((pass * 4 + slice + 1) / (T_COST * 4));
    }
  }
}
