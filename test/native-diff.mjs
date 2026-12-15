// Oracle for the native engine: re-runs the cases dumped by `hartii-rx diff --out FILE` on the slow BigInt
// reference VM (test/refvm.mjs, exact directed rounding) and compares register-file and scratchpad hashes.
// Usage: node test/native-diff.mjs FILE [iterations]
import fs from 'node:fs';
import { blake2b } from '../src/engine/blake2b.mjs';
import { fillAes1Rx4, fillAes4Rx4 } from '../src/engine/aes.mjs';
import { refRun } from './refvm.mjs';
import { exactFP } from './exactfp.mjs';

const file = process.argv[2], iters = Number(process.argv[3] || 24);
const M64 = (1n << 64n) - 1n;
function splitmix(j) {
  let z = (BigInt(j) + 0x9e3779b97f4a7c15n) & M64;
  z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & M64;
  z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & M64;
  return z ^ (z >> 31n);
}
const rd = (addr) => { const w0 = addr / 8; const o = []; for (let i = 0; i < 8; i++) o.push(splitmix(w0 + i)); return o; };
const hexOf = (u8) => Buffer.from(u8).toString('hex');
let bad = 0, n = 0;
for (const line of fs.readFileSync(file, 'utf8').trim().split('\n')) {
  const [s, m, rfHash, spHash, fprcExp] = line.split(' ');
  const h0 = blake2b(new TextEncoder().encode(`diff${s}-${m}`), 64);
  const state = new Int32Array(16); state.set(new Int32Array(h0.buffer, h0.byteOffset, 16));
  const spw = new Int32Array(2097152 / 4);
  fillAes1Rx4(state, spw, 0, 2097152);
  const prog = new Int32Array(544); fillAes4Rx4(state, prog, 0, 2176);
  const ref = refRun(prog, spw, rd, Number(m), iters, exactFP);
  const rf = Buffer.alloc(256);
  const put = (off, v) => rf.writeBigUInt64LE(BigInt.asUintN(64, v), off);
  for (let i = 0; i < 8; i++) { put(i * 8, ref.r[i]); put(64 + i * 8, ref.f[i]); put(128 + i * 8, ref.e[i]); put(192 + i * 8, ref.a[i]); }
  const gotRf = hexOf(blake2b(new Uint8Array(rf), 32));
  const gotSp = hexOf(blake2b(new Uint8Array(spw.buffer), 32));
  n++;
  if (gotRf !== rfHash || gotSp !== spHash || String(ref.fprc) !== fprcExp) { bad++; console.log(`MISMATCH case ${s} mode ${m}: rf ${gotRf === rfHash} sp ${gotSp === spHash} fprc ${ref.fprc} vs ${fprcExp}`); }
}
console.log(`${n} cases against the BigInt reference VM: ${bad} mismatches`);
process.exit(bad ? 1 : 0);
