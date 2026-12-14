// Hartii Labs RandomX engine - 64-bit helpers on (lo, hi) Int32 pairs. No BigInt in hot paths.
// These functions are also embedded (via toString) into generated code, so they must be
// self-contained apart from the shared `HI` variable and each other.

let HI = 0;
export function hiWord() { return HI; }

// Unsigned 32x32 -> 64. Returns low word, sets HI to the high word.
export function umul(a, b) {
  const a0 = a & 0xffff, a1 = a >>> 16, b0 = b & 0xffff, b1 = b >>> 16;
  const p00 = Math.imul(a0, b0), p01 = Math.imul(a0, b1), p10 = Math.imul(a1, b0);
  const mid = (p00 >>> 16) + (p01 & 0xffff) + (p10 & 0xffff);
  HI = (Math.imul(a1, b1) + (p01 >>> 16) + (p10 >>> 16) + (mid >>> 16)) | 0;
  return (p00 & 0xffff) | (mid << 16);
}

// Unsigned 64x64 -> high 64 bits. Returns low word of the result, sets HI to the high word.
export function mulhU(al, ah, bl, bh) {
  umul(al, bl); const llh = HI;
  const lhl = umul(al, bh), lhh = HI;
  const hll = umul(ah, bl), hlh = HI;
  const hhl = umul(ah, bh), hhh = HI;
  const t = (llh >>> 0) + (lhl >>> 0) + (hll >>> 0);
  const u = (lhh >>> 0) + (hlh >>> 0) + (hhl >>> 0) + ((t / 4294967296) | 0);
  HI = (hhh + ((u / 4294967296) | 0)) | 0;
  return u | 0;
}

// Signed 64x64 -> high 64 bits.
export function mulhS(al, ah, bl, bh) {
  let rl = mulhU(al, ah, bl, bh);
  let rh = HI;
  if (ah < 0) { const t = (rl >>> 0) - (bl >>> 0); rh = (rh - bh - (t < 0 ? 1 : 0)) | 0; rl = t | 0; }
  if (bh < 0) { const t = (rl >>> 0) - (al >>> 0); rh = (rh - ah - (t < 0 ? 1 : 0)) | 0; rl = t | 0; }
  HI = rh;
  return rl;
}


/** randomx_reciprocal(divisor): floor(2^x / divisor), x the largest with result < 2^64. Returns [lo, hi] Int32. */
export function reciprocal(divisor) {
  const d = BigInt(divisor >>> 0);
  const shift = BigInt(d.toString(2).length);
  const r = (1n << (63n + shift)) / d;
  return [Number(r & 0xffffffffn) | 0, Number((r >> 32n) & 0xffffffffn) | 0];
}

// Low 64 bits of an unsigned 64x64 product. Returns low word, sets HI to the high word.
export function mulLo(al, ah, bl, bh) {
  const a0 = al & 0xffff, a1 = al >>> 16, b0 = bl & 0xffff, b1 = bl >>> 16;
  const p00 = Math.imul(a0, b0), p01 = Math.imul(a0, b1), p10 = Math.imul(a1, b0);
  const mid = (p00 >>> 16) + (p01 & 0xffff) + (p10 & 0xffff);
  HI = (Math.imul(a1, b1) + (p01 >>> 16) + (p10 >>> 16) + (mid >>> 16) + Math.imul(al, bh) + Math.imul(ah, bl)) | 0;
  return (p00 & 0xffff) | (mid << 16);
}

export const HELPER_SRC = 'let HI = 0;\n' + [umul, mulhU, mulhS, mulLo].map((f) => f.toString()).join('\n') + '\n';
