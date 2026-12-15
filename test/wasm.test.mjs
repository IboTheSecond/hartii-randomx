// WebAssembly engine tests: every component against the JavaScript engine / the exact BigInt reference.
import test from 'node:test';
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import { WasmEngine, createMemory, memoryPlan } from '../src/wasm/api.mjs';
import { instantiateRuntime } from '../src/wasm/runtime.mjs';
import { C_PROG, C_MISC, C_REGS, C_F, C_E, C_STATE, CTX_SIZE } from '../src/wasm/layout.mjs';
import { blake2b } from '../src/engine/blake2b.mjs';
import { fillAes1Rx4, fillAes4Rx4, hashAes1Rx4 } from '../src/engine/aes.mjs';
import * as J from '../src/engine/fpu.mjs';
import { RandomXVM, makeCache, buildPrograms } from '../src/engine/randomx.mjs';
import { initDatasetItem } from '../src/engine/superscalar.mjs';
import { HASH_VECTORS, CACHE_WORDS_000, DATASET_ITEMS_000 } from '../src/vectors.mjs';
import { hexToBytes, bytesToHex } from '../src/engine/util.mjs';
import { refRun } from './refvm.mjs';
import { exactFP } from './exactfp.mjs';

const enc = new TextEncoder();
const plan = memoryPlan(1, false);
const mem = createMemory(plan);
const eng = new WasmEngine(mem, plan, 0);
const rt = eng.rt;
const ctx = plan.threadBase(0);

test('wasm BLAKE2b equals the JS implementation (all block boundaries)', () => {
  const u8 = new Uint8Array(mem.buffer);
  const IN = 0x300000, OUT = 0x301000, SCR = ctx + 0x1200;
  for (const len of [0, 1, 76, 127, 128, 129, 255, 256, 257, 1000]) for (const ol of [32, 64]) {
    const inp = crypto.randomBytes(len); u8.set(inp, IN);
    rt.blake2b(IN, len, OUT, ol, SCR);
    assert.deepEqual(Buffer.from(u8.slice(OUT, OUT + ol)), Buffer.from(blake2b(inp, ol)), `len ${len} out ${ol}`);
  }
});

test('wasm AES generators and hash equal the JS implementation', () => {
  const i32 = new Int32Array(mem.buffer);
  const rnd = (n) => Int32Array.from({ length: n }, () => crypto.randomInt(0, 2 ** 32) | 0);
  const ST = 0x302000 >> 2, OUT = 0x310000 >> 2;
  let st = rnd(16), st2 = Int32Array.from(st); i32.set(st, ST);
  rt.aesFill1R(ST * 4, OUT * 4, 8192);
  const e1 = new Int32Array(2048); fillAes1Rx4(st2, e1, 0, 8192);
  assert.deepEqual(Array.from(i32.subarray(OUT, OUT + 2048)), Array.from(e1));
  assert.deepEqual(Array.from(i32.subarray(ST, ST + 16)), Array.from(st2));
  st = rnd(16); i32.set(st, ST);
  rt.aesFill4R(ST * 4, OUT * 4, 2176);
  const e4 = new Int32Array(544); fillAes4Rx4(st, e4, 0, 2176);
  assert.deepEqual(Array.from(i32.subarray(OUT, OUT + 544)), Array.from(e4));
  const data = rnd(4096); i32.set(data, OUT);
  rt.aesHash1R(OUT * 4, 16384, 0x320000);
  const eh = new Int32Array(16); hashAes1Rx4(data, 0, 16384, eh);
  assert.deepEqual(Array.from(i32.subarray(0x320000 >> 2, (0x320000 >> 2) + 16)), Array.from(eh));
});

test('wasm directed-rounding float ops (scalar and SIMD) equal the JS port bit for bit', () => {
  const f = new Float64Array(mem.buffer, 0x330000, 8), PA = 0x330000, PB = 0x330010, PO = 0x330020, PO2 = 0x330030;
  const bb = new BigUint64Array(1), ff = new Float64Array(bb.buffer);
  let s = 88172645463325252n;
  const rnd = () => { s ^= s << 13n; s &= 0xffffffffffffffffn; s ^= s >> 7n; s ^= s << 17n; s &= 0xffffffffffffffffn; return s; };
  const rf = (k) => {
    const r = rnd();
    switch (k % 7) {
      case 0: return Number(r & 0xfffffn) - 500000;
      case 1: { const e = Number((r >> 52n) & 0x7ffn); bb[0] = (r & 0x800fffffffffffffn) | (BigInt(1023 + (e % 80) - 40) << 52n); return ff[0]; }
      case 2: { bb[0] = (r & 0x800fffffffffffffn) | (BigInt(1023 + Number((r >> 56n) % 1000n) - 500) << 52n); return ff[0]; }
      case 3: return (Number(r & 0xffffffffn) | 0) * (2 ** (Number((r >> 40n) % 64n) - 32));
      case 4: { bb[0] = (r & 0x800fffffffffffffn) | (BigInt(0x7fe - Number((r >> 60n) % 3n)) << 52n); return ff[0]; }
      case 5: return Number(r & 0xffn) - 100;
      default: { bb[0] = r; return ff[0]; }
    }
  };
  const same = (p, q) => (p !== p && q !== q) || Object.is(p, q);
  const jsOp = [(a, b, m) => J.addR(a, b, m), (a, b, m) => J.subR(a, b, m), (a, b, m) => J.mulR(a, b, m), (a, b, m) => J.divR(a, b, m), (a, b, m) => J.sqrtR(a, m)];
  let bad = 0;
  for (let i = 0; i < 60000; i++) {
    const a0 = rf(i), a1 = rf(i + 3), b0 = rf(i >> 1), b1 = rf((i >> 1) + 5), mode = 1 + (i % 3), op = (i >> 2) % 5;
    f[0] = a0; f[1] = a1; f[2] = b0; f[3] = b1;
    rt.vtest(op, PA, PB, PO, mode, 0); rt.vtest(op, PA, PB, PO2, mode, 1);
    const e0 = jsOp[op](a0, b0, mode), e1 = jsOp[op](a1, b1, mode);
    if (!same(e0, f[4]) || !same(e1, f[5]) || !same(e0, f[6]) || !same(e1, f[7])) bad++;
  }
  assert.equal(bad, 0);
});

// random cache content shared by the next tests (and a JS cache over the same memory for the references)
const key = enc.encode('wasm diff key');
const cacheMem = eng.cacheView(); { let x = 4242; for (let i = 0; i < cacheMem.length; i++) { x = (Math.imul(x, 1103515245) + 12345) | 0; cacheMem[i] = x; } }
const jsCache = makeCache(key, cacheMem);
eng.prepareSeed(key);

test('wasm SuperscalarHash items equal the JS generator', () => {
  const exp = new Int32Array(16), st = new Int32Array(16);
  for (const item of [0, 1, 2, 77, 12345, 5000000, 20000000, 34078717]) {
    initDatasetItem(jsCache.mem, jsCache.comp, item, exp, 0, st);
    assert.deepEqual(Array.from(eng.datasetItem(item)), Array.from(exp), 'item ' + item);
  }
  // the bulk filler writes the same words
  const out = plan.threadBase(0) + CTX_SIZE; // scratchpad as target
  eng.ss.fill(100, 108, out);
  const got = new Int32Array(mem.buffer, out + 100 * 64, 16 * 8); // item i lands at outBase + 64 * i
  for (let i = 0; i < 8; i++) { initDatasetItem(jsCache.mem, jsCache.comp, 100 + i, exp, 0, st); assert.deepEqual(Array.from(got.subarray(16 * i, 16 * i + 16)), Array.from(exp)); }
});

for (const vmMode of ['interp', 'jit']) {
  test(`wasm ${vmMode} VM equals the exact BigInt reference VM in every rounding mode`, () => {
    const vm = eng.hasher(vmMode); vm.mode = vmMode; vm.iterations = 96;
    const tmp = new Int32Array(16), st = new Int32Array(16);
    const rd = (addr) => { initDatasetItem(jsCache.mem, jsCache.comp, addr >>> 6, tmp, 0, st); const o = []; for (let i = 0; i < 8; i++) o.push((BigInt(tmp[2 * i + 1] >>> 0) << 32n) | BigInt(tmp[2 * i] >>> 0)); return o; };
    const i32 = new Int32Array(mem.buffer), spad = ctx + CTX_SIZE;
    for (let mode = 0; mode < 4; mode++) {
      for (let rep = 0; rep < 2; rep++) {
        const h0 = blake2b(enc.encode('wseed' + mode + ':' + rep), 64);
        const state = new Int32Array(16); state.set(new Int32Array(h0.buffer, h0.byteOffset, 16));
        i32.set(state, (ctx + C_STATE) >> 2);
        rt.aesFill1R(ctx + C_STATE, spad, 2097152);
        const sp = Int32Array.from(new Int32Array(mem.buffer, spad, 524288));
        const prog = new Int32Array(544); fillAes4Rx4(state, prog, 0, 2176);
        i32.set(prog, (ctx + C_PROG) >> 2);
        i32[(ctx + C_MISC) >> 2] = mode;
        const ref = refRun(prog, sp, rd, mode, 96, exactFP);
        vm.runProgram();
        const u = new BigUint64Array(mem.buffer, ctx, 32); // r[8], f[8], e[8], a[8] lanes
        for (let i = 0; i < 8; i++) {
          assert.equal(u[i], ref.r[i], `r${i} mode ${mode}`);
          assert.equal(u[8 + i], ref.f[i], `f${i} mode ${mode}`);
          assert.equal(u[16 + i], ref.e[i], `e${i} mode ${mode}`);
        }
        assert.equal(i32[(ctx + C_MISC) >> 2], ref.fprc);
        assert.deepEqual(Array.from(new Int32Array(mem.buffer, spad, 524288)), Array.from(sp));
      }
    }
  });
}

test('wasm engine hashes equal the JS engine hashes (reduced iteration count, both VMs)', () => {
  const js = new RandomXVM({ cache: jsCache });
  for (const vmMode of ['interp', 'jit']) {
    const vm = eng.hasher(vmMode); vm.mode = vmMode; vm.iterations = js.iterations = 6;
    for (let k = 0; k < 6; k++) {
      const input = enc.encode(`input ${k} ${vmMode}`);
      assert.equal(bytesToHex(vm.hash(input)), bytesToHex(js.hash(input)));
    }
  }
});

test('official vectors through the wasm engine (cache words, dataset items, all 5 hashes)', () => {
  const vm = eng.hasher('interp'); vm.mode = 'interp'; vm.iterations = 2048;
  let cur = null;
  for (const v of HASH_VECTORS) {
    if (cur !== v.key) {
      eng.fillCache(enc.encode(v.key)); eng.prepareSeed(enc.encode(v.key)); cur = v.key;
      if (v.key === 'test key 000') {
        const u = new BigUint64Array(mem.buffer, plan.cacheBase, eng.cacheWords / 2);
        for (const [i, e] of CACHE_WORDS_000) assert.equal(u[i], e, 'cache word ' + i);
        for (const [item, e] of DATASET_ITEMS_000) { const it = eng.datasetItem(item); assert.equal((BigInt(it[1] >>> 0) << 32n) | BigInt(it[0] >>> 0), e, 'item ' + item); }
      }
    }
    const input = v.inputHex ? hexToBytes(v.inputHex) : enc.encode(v.input);
    assert.equal(bytesToHex(vm.hash(input)), v.hash, v.name);
  }
});
