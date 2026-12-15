// Hartii Labs RandomX - WebAssembly runtime part 1: BLAKE2b and the AES generators (defs for sxModule).
import { I32, I64, F64, V128 } from './asm.mjs';
import { GEN1R, GEN4R, HASH_STATE, HASH_XKEY0, HASH_XKEY1, Te0, Te1, Te2, Te3, Td0, Td1, Td2, Td3 } from '../engine/aes.mjs';
import { TE, TD } from './layout.mjs';

const IV = [
  0x6a09e667f3bcc908n, 0xbb67ae8584caa73bn, 0x3c6ef372fe94f82bn, 0xa54ff53a5f1d36f1n,
  0x510e527fade682d1n, 0x9b05688c2b3e6c1fn, 0x1f83d9abfb41bd6bn, 0x5be0cd19137e2179n,
];
const SIGMA = [
  [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
  [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4], [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
  [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13], [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
  [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11], [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
  [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5], [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];
SIGMA.push(SIGMA[0], SIGMA[1]);

const v = (i) => 'v' + i;
function G(a, b, c, d, mx, my) {
  const m = (k) => ['load', 'i64.load', 'scr', 64 + 8 * k];
  return [
    ['set', v(a), ['i64.add', ['i64.add', v(a), v(b)], m(mx)]],
    ['set', v(d), ['i64.rotr', ['i64.xor', v(d), v(a)], 32n]],
    ['set', v(c), ['i64.add', v(c), v(d)]],
    ['set', v(b), ['i64.rotr', ['i64.xor', v(b), v(c)], 24n]],
    ['set', v(a), ['i64.add', ['i64.add', v(a), v(b)], m(my)]],
    ['set', v(d), ['i64.rotr', ['i64.xor', v(d), v(a)], 16n]],
    ['set', v(c), ['i64.add', v(c), v(d)]],
    ['set', v(b), ['i64.rotr', ['i64.xor', v(b), v(c)], 63n]],
  ];
}

function blakeDefs() {
  const body = [];
  for (let i = 0; i < 8; i++) body.push(['set', v(i), ['load', 'i64.load', 'scr', 8 * i]], ['set', v(8 + i), IV[i]]);
  body.push(['set', v(12), ['i64.xor', v(12), 'ctr']]);
  body.push(['if', 'last', [['set', v(14), ['i64.xor', v(14), -1n]]]]);
  for (let r = 0; r < 12; r++) {
    const s = SIGMA[r];
    body.push(...G(0, 4, 8, 12, s[0], s[1]), ...G(1, 5, 9, 13, s[2], s[3]), ...G(2, 6, 10, 14, s[4], s[5]), ...G(3, 7, 11, 15, s[6], s[7]),
      ...G(0, 5, 10, 15, s[8], s[9]), ...G(1, 6, 11, 12, s[10], s[11]), ...G(2, 7, 8, 13, s[12], s[13]), ...G(3, 4, 9, 14, s[14], s[15]));
  }
  for (let i = 0; i < 8; i++) body.push(['store', 'i64.store', 'scr', ['i64.xor', ['load', 'i64.load', 'scr', 8 * i], ['i64.xor', v(i), v(8 + i)]], 8 * i]);
  const compress = {
    name: 'b2compress', params: [['scr', I32], ['ctr', I64], ['last', I32]],
    locals: Array.from({ length: 16 }, (_, i) => [v(i), I64]), body,
  };
  const main = {
    name: 'blake2b', export: true, params: [['inp', I32], ['len', I32], ['out', I32], ['outLen', I32], ['scr', I32]],
    locals: [['off', I32]],
    body: [
      ...IV.map((x, i) => (i === 0
        ? ['store', 'i64.store', 'scr', ['i64.xor', x, ['i64.extend_i32_u', ['i32.or', 0x01010000, 'outLen']]], 0]
        : ['store', 'i64.store', 'scr', x, 8 * i])),
      ['set', 'off', 0],
      ['block', 'done', [['loop', 'again', [
        ['br_if', 'done', ['i32.le_u', ['i32.sub', 'len', 'off'], 128]],
        ['memcopy', ['i32.add', 'scr', 64], ['i32.add', 'inp', 'off'], 128],
        ['set', 'off', ['i32.add', 'off', 128]],
        ['call', 'b2compress', 'scr', ['i64.extend_i32_u', 'off'], 0],
        ['br', 'again'],
      ]]]],
      ['memfill', ['i32.add', 'scr', 64], 0, 128],
      ['memcopy', ['i32.add', 'scr', 64], ['i32.add', 'inp', 'off'], ['i32.sub', 'len', 'off']],
      ['call', 'b2compress', 'scr', ['i64.extend_i32_u', 'len'], 1],
      ['memcopy', 'out', 'scr', 'outLen'],
    ],
  };
  return [compress, main];
}

// ---- AES ----
const sName = (i) => 's' + i;
const tbl = (base, k) => base + 1024 * k;
// byte k of word w, scaled by 4 (table index * 4)
function byteIdx(w, k) {
  if (k === 0) return ['i32.and', ['i32.shl', w, 2], 0x3fc];
  const sh = [0, 6, 14, 22][k];
  return ['i32.and', ['i32.shr_u', w, sh], 0x3fc];
}
// One round on state words s[base..base+3]; key(j) is a node giving the key word j.
function aesRound(enc, base, key) {
  const out = [];
  for (let j = 0; j < 4; j++) {
    const src = enc ? [j, (j + 1) % 4, (j + 2) % 4, (j + 3) % 4] : [j, (j + 3) % 4, (j + 2) % 4, (j + 1) % 4];
    const T = enc ? TE : TD;
    let e = ['i32.xor', ['load', 'i32.load', byteIdx(sName(base + src[0]), 0), tbl(T, 0)], ['load', 'i32.load', byteIdx(sName(base + src[1]), 1), tbl(T, 1)]];
    e = ['i32.xor', e, ['load', 'i32.load', byteIdx(sName(base + src[2]), 2), tbl(T, 2)]];
    e = ['i32.xor', e, ['load', 'i32.load', byteIdx(sName(base + src[3]), 3), tbl(T, 3)]];
    out.push(['set', 't' + j, ['i32.xor', e, key(j)]]);
  }
  for (let j = 0; j < 4; j++) out.push(['set', sName(base + j), 't' + j]);
  return out;
}
const kconst = (K) => (j) => K[j] | 0;
const stateLocals = () => [...Array.from({ length: 16 }, (_, i) => [sName(i), I32]), ['t0', I32], ['t1', I32], ['t2', I32], ['t3', I32], ['p', I32], ['end', I32]];
const loadState = (ptr) => Array.from({ length: 16 }, (_, i) => ['set', sName(i), ['load', 'i32.load', ptr, 4 * i]]);
const storeState = (ptr, off = 0) => Array.from({ length: 16 }, (_, i) => ['store', 'i32.store', ptr, sName(i), off + 4 * i]);

function aesDefs() {
  const fill1 = {
    name: 'aesFill1R', export: true, params: [['state', I32], ['out', I32], ['nbytes', I32]], locals: stateLocals(),
    body: [
      ...loadState('state'),
      ['set', 'p', 'out'], ['set', 'end', ['i32.add', 'out', 'nbytes']],
      ['block', 'done', [['loop', 'again', [
        ['br_if', 'done', ['i32.ge_u', 'p', 'end']],
        ...aesRound(false, 0, kconst(GEN1R[0])), ...aesRound(true, 4, kconst(GEN1R[1])),
        ...aesRound(false, 8, kconst(GEN1R[2])), ...aesRound(true, 12, kconst(GEN1R[3])),
        ...storeState('p'),
        ['set', 'p', ['i32.add', 'p', 64]],
        ['br', 'again'],
      ]]]],
      ...storeState('state'),
    ],
  };
  const body4 = [];
  for (let k = 0; k < 4; k++) {
    body4.push(...aesRound(false, 0, kconst(GEN4R[k])), ...aesRound(true, 4, kconst(GEN4R[k])),
      ...aesRound(false, 8, kconst(GEN4R[k + 4])), ...aesRound(true, 12, kconst(GEN4R[k + 4])));
  }
  const fill4 = {
    name: 'aesFill4R', export: true, params: [['state', I32], ['out', I32], ['nbytes', I32]], locals: stateLocals(),
    body: [
      ...loadState('state'),
      ['set', 'p', 'out'], ['set', 'end', ['i32.add', 'out', 'nbytes']],
      ['block', 'done', [['loop', 'again', [
        ['br_if', 'done', ['i32.ge_u', 'p', 'end']],
        ...body4,
        ...storeState('p'),
        ['set', 'p', ['i32.add', 'p', 64]],
        ['br', 'again'],
      ]]]],
    ],
  };
  const keyFromInput = (off) => (j) => ['load', 'i32.load', 'p', off + 4 * j];
  const initState = [];
  for (let l = 0; l < 4; l++) for (let i = 0; i < 4; i++) initState.push(['set', sName(l * 4 + i), HASH_STATE[l][i] | 0]);
  const hash = {
    name: 'aesHash1R', export: true, params: [['inp', I32], ['nbytes', I32], ['out', I32]], locals: stateLocals(),
    body: [
      ...initState,
      ['set', 'p', 'inp'], ['set', 'end', ['i32.add', 'inp', 'nbytes']],
      ['block', 'done', [['loop', 'again', [
        ['br_if', 'done', ['i32.ge_u', 'p', 'end']],
        ...aesRound(true, 0, keyFromInput(0)), ...aesRound(false, 4, keyFromInput(16)),
        ...aesRound(true, 8, keyFromInput(32)), ...aesRound(false, 12, keyFromInput(48)),
        ['set', 'p', ['i32.add', 'p', 64]],
        ['br', 'again'],
      ]]]],
      ...[HASH_XKEY0, HASH_XKEY1].flatMap((xk) => [
        ...aesRound(true, 0, kconst(xk)), ...aesRound(false, 4, kconst(xk)), ...aesRound(true, 8, kconst(xk)), ...aesRound(false, 12, kconst(xk)),
      ]),
      ...storeState('out'),
    ],
  };
  return [fill1, fill4, hash];
}

export function coreDefs() { return [...blakeDefs(), ...aesDefs()]; }

/** Write the AES lookup tables into a memory (Uint8Array/Int32 view base 0). */
export function initTables(buffer) {
  const i32 = new Int32Array(buffer, 0, (TD + 4096) / 4);
  [Te0, Te1, Te2, Te3].forEach((t, k) => i32.set(t, (TE + 1024 * k) / 4));
  [Td0, Td1, Td2, Td3].forEach((t, k) => i32.set(t, (TD + 1024 * k) / 4));
}
