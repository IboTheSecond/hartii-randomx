// Hartii Labs RandomX miner - Monero stratum protocol helpers (pure, no Node-only APIs).

/** Offset of the 4-byte nonce inside a Monero hashing blob. */
export const NONCE_OFFSET = 39;

export function hexToBytes(hex) {
  if (hex.length % 2) throw new Error('odd hex length');
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i++) {
    const v = parseInt(hex.substr(i * 2, 2), 16);
    if (Number.isNaN(v)) throw new Error('bad hex');
    out[i] = v;
  }
  return out;
}
export function bytesToHex(b) {
  let s = '';
  for (let i = 0; i < b.length; i++) s += (b[i] < 16 ? '0' : '') + b[i].toString(16);
  return s;
}

/**
 * Parse a pool target into a 64-bit threshold {hi, lo} (unsigned 32-bit words).
 * 4-byte (8 hex) compact target t: target64 = 0xFFFFFFFFFFFFFFFF / (0xFFFFFFFF / t)  (XMRig convention).
 * 8-byte (16 hex) target: little-endian u64.
 */
export function parseTarget(hex) {
  let t64;
  if (hex.length === 8) {
    const b = hexToBytes(hex);
    const t = BigInt(((b[3] << 24) | (b[2] << 16) | (b[1] << 8) | b[0]) >>> 0);
    if (t === 0n) throw new Error('zero target');
    t64 = 0xFFFFFFFFFFFFFFFFn / (0xFFFFFFFFn / t);
  } else if (hex.length === 16) {
    const b = hexToBytes(hex);
    t64 = 0n;
    for (let i = 7; i >= 0; i--) t64 = (t64 << 8n) | BigInt(b[i]);
  } else throw new Error('unsupported target length ' + hex.length);
  return { hi: Number(t64 >> 32n), lo: Number(t64 & 0xFFFFFFFFn), value: t64, difficulty: Number(0xFFFFFFFFFFFFFFFFn / (t64 || 1n)) };
}

/** True when the last 8 bytes of the 32-byte hash (little endian u64) are below the target. */
export function meetsTarget(hash, target) {
  const hi = (hash[31] * 16777216) + ((hash[30] << 16) | (hash[29] << 8) | hash[28]);
  if (hi !== target.hi) return hi < target.hi;
  const lo = (hash[27] * 16777216) + ((hash[26] << 16) | (hash[25] << 8) | hash[24]);
  return lo < target.lo;
}

export function setNonce(blob, nonce) {
  blob[NONCE_OFFSET] = nonce & 255;
  blob[NONCE_OFFSET + 1] = (nonce >>> 8) & 255;
  blob[NONCE_OFFSET + 2] = (nonce >>> 16) & 255;
  blob[NONCE_OFFSET + 3] = (nonce >>> 24) & 255;
}

export function nonceHex(nonce) {
  const b = new Uint8Array(4);
  b[0] = nonce & 255; b[1] = (nonce >>> 8) & 255; b[2] = (nonce >>> 16) & 255; b[3] = (nonce >>> 24) & 255;
  return bytesToHex(b);
}

/** Expected seconds per share at a hashrate for a given pool difficulty. */
export function secondsPerShare(difficulty, hashrate) { return difficulty / hashrate; }
