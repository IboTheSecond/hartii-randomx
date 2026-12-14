import test from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import { blake2b } from '../src/engine/blake2b.mjs';
import { mulhU, mulhS, mulLo, hiWord, reciprocal } from '../src/engine/math64.mjs';
import * as fpu from '../src/engine/fpu.mjs';
import { fillAes1Rx4 } from '../src/engine/aes.mjs';
import { bytesToHex, hexToBytes } from '../src/engine/util.mjs';
import { exactFP } from './exactfp.mjs';
import { RECIPROCALS } from '../src/vectors.mjs';

test('blake2b-512 matches node crypto', () => {
  for (const len of [0, 1, 3, 127, 128, 129, 300, 2176]) {
    const data = new Uint8Array(len).map((_, i) => (i * 31 + 7) & 255);
    assert.equal(bytesToHex(blake2b(data, 64)), crypto.createHash('blake2b512').update(data).digest('hex'));
  }
});

test('blake2b-256 known answer', () => {
  assert.equal(bytesToHex(blake2b(new TextEncoder().encode('abc'), 32)), 'bddd813c634239723171ef3fee98579b94964e3bb1cb3e427262c8c068d52319');
});

test('64-bit multiply helpers match BigInt (edge words included)', () => {
  const W = [0, 1, 2, 0x7fffffff, 0x80000000, 0x80000001, 0xffffffff, 0xfffffffe, 0x10000, 0xffff, 0xdeadbeef];
  const rnd = () => (Math.random() < 0.5 ? W[Math.floor(Math.random() * W.length)] : Math.floor(Math.random() * 4294967296));
  const M = (1n << 64n) - 1n;
  for (let i = 0; i < 200000; i++) {
    const al = rnd(), ah = rnd(), bl = rnd(), bh = rnd();
    const A = (BigInt(ah) << 32n) | BigInt(al), B = (BigInt(bh) << 32n) | BigInt(bl);
    const got = (lo) => (BigInt(hiWord() >>> 0) << 32n) | BigInt(lo >>> 0);
    assert.equal(got(mulLo(al | 0, ah | 0, bl | 0, bh | 0)), (A * B) & M);
    assert.equal(got(mulhU(al | 0, ah | 0, bl | 0, bh | 0)), (A * B) >> 64n);
    assert.equal(got(mulhS(al | 0, ah | 0, bl | 0, bh | 0)), BigInt.asUintN(64, (BigInt.asIntN(64, A) * BigInt.asIntN(64, B)) >> 64n));
  }
});

test('randomx_reciprocal vectors', () => {
  for (const [d, exp] of RECIPROCALS) {
    const [l, h] = reciprocal(d);
    assert.equal((BigInt(h >>> 0) << 32n) | BigInt(l >>> 0), exp, 'divisor ' + d);
  }
});

test('AesGenerator1R official vector (first 32 bytes)', () => {
  const st = new Uint8Array(64); st.set(hexToBytes('6c19536eb2de31b6c0065f7f116e86f960d8af0c57210a6584c3237b9d064dc7'));
  const state = new Int32Array(st.buffer);
  const out = new Int32Array(16);
  fillAes1Rx4(state, out, 0, 64);
  assert.equal(bytesToHex(new Uint8Array(out.buffer).slice(0, 32)), 'fa89397dd6ca422513aeadba3f124b5540324c4ad4b6db434394307a17c833ab');
});

test('directed rounding matches exact BigInt rounding (add, sub, mul, div, sqrt)', () => {
  const rnd = () => (Math.random() * 2 - 1) * Math.pow(2, Math.floor(Math.random() * 600 - 300));
  for (let i = 0; i < 20000; i++) {
    const a = rnd(), b = rnd(), mode = Math.floor(Math.random() * 4);
    for (const k of ['addR', 'subR', 'mulR', 'divR']) assert.ok(Object.is(exactFP[k](a, b, mode), fpu[k](a, b, mode)), `${k} ${a} ${b} ${mode}`);
    assert.ok(Object.is(exactFP.sqrtR(Math.abs(a), mode), fpu.sqrtR(Math.abs(a), mode)), `sqrt ${a} ${mode}`);
  }
});

test('regression: one-ulp step carries across the low word (bug found in 0.1.0 development)', () => {
  const a = -8802592.583165305, b = 15.416834693983773; // exact result lies just beyond -8802608 + 1ulp
  assert.ok(Object.is(fpu.subR(a, b, 1), exactFP.subR(a, b, 1)));
});

test('overflow follows IEEE directed rounding and large operands stay exact', () => {
  const MAX = Number.MAX_VALUE;
  assert.equal(fpu.mulR(MAX, 2, 3), MAX);
  assert.equal(fpu.mulR(MAX, 2, 1), MAX);
  assert.equal(fpu.mulR(MAX, 2, 2), Infinity);
  assert.equal(fpu.mulR(-MAX, 2, 1), -Infinity);
  assert.equal(fpu.mulR(-MAX, 2, 2), -MAX);
  assert.equal(fpu.sqrtR(MAX, 3), exactFP.sqrtR(MAX, 3));
  assert.equal(fpu.sqrtR(MAX, 2), exactFP.sqrtR(MAX, 2));
  assert.equal(fpu.addR(MAX, MAX, 3), MAX);
});
