// Hartii Labs RandomX engine - IEEE-754 directed rounding emulation on top of round-to-nearest JS doubles.
// Modes follow the RandomX FPRC encoding: 0 nearest, 1 down (-inf), 2 up (+inf), 3 toward zero.
// Each operation computes the round-to-nearest result and an exactly-representable error term
// (TwoSum / Dekker TwoProduct / division and sqrt remainders), then steps one ulp when the exact
// result lies on the wrong side. Valid for the (bounded, normal) value ranges RandomX produces.

const f64 = new Float64Array(1);
const u32 = new Uint32Array(f64.buffer);

function nextUp(x) {
  f64[0] = x;
  if (x > 0) { { const l = (u32[0] + 1) >>> 0; u32[0] = l; if (l === 0) u32[1]++; } } else if (x < 0) { if (u32[0]-- === 0) u32[1]--; } else { u32[0] = 1; u32[1] = 0; }
  return f64[0];
}
function nextDown(x) {
  f64[0] = x;
  if (x > 0) { if (u32[0]-- === 0) u32[1]--; } else if (x < 0) { { const l = (u32[0] + 1) >>> 0; u32[0] = l; if (l === 0) u32[1]++; } } else { u32[0] = 1; u32[1] = 0x80000000; }
  return f64[0];
}

// Pick the correct neighbour: `err` is the signed exact residual (true - nearest).
function adjust(r, err, mode) {
  if (err === 0 || mode === 0) return r;
  if (mode === 1) return err < 0 ? nextDown(r) : r;
  if (mode === 2) return err > 0 ? nextUp(r) : r;
  // toward zero
  if (r > 0) return err < 0 ? nextDown(r) : r;
  if (r < 0) return err > 0 ? nextUp(r) : r;
  return r;
}

const MAX = 1.7976931348623157e308;
const BIG = 8.0e298;            // operands above this need pre-scaling before Dekker splitting (2^996 would overflow)
const SCALE_DOWN = 7.888609052210118e-31; // 2^-100, exact
const SCALE_UP = 1.2676506002282294e30;   // 2^100, exact

// Overflow of finite operands: the exact result is beyond the largest double. IEEE-754 gives +-infinity
// only when the rounding direction points away from zero; otherwise the largest finite value.
function overflow(r, mode) {
  if (r > 0) return (mode === 1 || mode === 3) ? MAX : r;
  return (mode === 2 || mode === 3) ? -MAX : r;
}

export function addR(a, b, mode) {
  const s = a + b;
  if (s - s !== 0) { // infinite or NaN result
    if (s === s && a - a === 0 && b - b === 0) return overflow(s, mode);
    return s;
  }
  const bb = s - a;
  const err = (a - (s - bb)) + (b - bb);
  return adjust(s, err, mode);
}

export function subR(a, b, mode) { return addR(a, -b, mode); }

const SPLIT = 134217729; // 2^27 + 1
function twoProdErr(a, b, p) {
  let c = SPLIT * a; const ah = c - (c - a), al = a - ah;
  c = SPLIT * b; const bh = c - (c - b), bl = b - bh;
  return ((ah * bh - p) + ah * bl + al * bh) + al * bl;
}

export function mulR(a, b, mode) {
  let p = a * b;
  const aa = a < 0 ? -a : a, ab = b < 0 ? -b : b;
  if (aa < BIG && ab < BIG && p - p === 0) return adjust(p, twoProdErr(a, b, p), mode);
  if (p !== p || a - a !== 0 || b - b !== 0) return p; // NaN or an infinite operand: IEEE result is exact
  // slow path: huge operand or overflowing product (finite operands). Scale the larger operand down by 2^-100.
  let x = a, y = b, k = 0;
  if (aa >= ab) { x = a * SCALE_DOWN; k = 1; } else { y = b * SCALE_DOWN; k = 1; }
  const q = x * y;                       // ~ p * 2^-100, finite
  const err = twoProdErr(x, y, q);
  const r = q * SCALE_UP;                // nearest-rounded result, may overflow to infinity (k always 1 here)
  if (r - r !== 0) return overflow(r, mode);
  return adjust(r, err, mode);
}

export function divR(a, b, mode) {
  const q = a / b;
  if (q - q !== 0 || a - a !== 0 || b - b !== 0 || b === 0) {
    if (q === q && a - a === 0 && b - b === 0 && b !== 0) return overflow(q, mode); // finite operands overflowed
    return q;
  }
  let aa = a, qq = q;
  const big = (q < 0 ? -q : q) > BIG;
  if (big) { aa = a * SCALE_DOWN; qq = q * SCALE_DOWN; }
  const p = qq * b;
  const rem = (aa - p) - twoProdErr(qq, b, p);
  const err = b < 0 ? -rem : rem;
  return adjust(q, err, mode);
}

export function sqrtR(a, mode) {
  const s = Math.sqrt(a);
  if (a > BIG) { // s*s could overflow: work on a * 2^-200 (exact), whose root is s * 2^-100
    const a2 = a * 6.223015277861142e-61; // 2^-200
    const s2 = Math.sqrt(a2);
    const p2 = s2 * s2;
    return adjust(s, (a2 - p2) - twoProdErr(s2, s2, p2), mode);
  }
  const p = s * s;
  const rem = (a - p) - twoProdErr(s, s, p);
  return adjust(s, rem, mode);
}
