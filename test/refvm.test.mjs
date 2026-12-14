// Differential test: the fast interpreter against the slow BigInt reference interpreter (test/refvm.mjs)
// that uses exact BigInt directed rounding. Random cache content, all four rounding modes.
import test from 'node:test';
import assert from 'node:assert/strict';
import { RandomXVM, makeCache, CACHE_WORDS } from '../src/engine/randomx.mjs';
import { initDatasetItem } from '../src/engine/superscalar.mjs';
import { blake2b } from '../src/engine/blake2b.mjs';
import { fillAes1Rx4, fillAes4Rx4 } from '../src/engine/aes.mjs';
import { refRun } from './refvm.mjs';
import { exactFP } from './exactfp.mjs';

test('fast VM equals reference VM for every rounding mode', () => {
  const mem = new Int32Array(CACHE_WORDS); let x = 12345;
  for (let i = 0; i < mem.length; i++) { x = (Math.imul(x, 1103515245) + 12345) | 0; mem[i] = x; }
  const cache = makeCache(new TextEncoder().encode('diff key'), mem);
  const vm = new RandomXVM({ cache });
  const tmp = new Int32Array(16), st = new Int32Array(16);
  const rd = (addr) => { initDatasetItem(mem, cache.comp, addr >>> 6, tmp, 0, st); const o = []; for (let i = 0; i < 8; i++) o.push((BigInt(tmp[2 * i + 1] >>> 0) << 32n) | BigInt(tmp[2 * i] >>> 0)); return o; };
  for (let mode = 0; mode < 4; mode++) {
    const h0 = blake2b(new TextEncoder().encode('seed' + mode), 64);
    const state = new Int32Array(16); state.set(new Int32Array(h0.buffer, h0.byteOffset, 16));
    fillAes1Rx4(state, vm.scratch, 0, 2097152);
    const sp = Int32Array.from(vm.scratch);
    const prog = new Int32Array(544); fillAes4Rx4(state, prog, 0, 2176);
    const ref = refRun(prog, sp, rd, mode, 96, exactFP);
    vm.iterations = 96; vm.fprc = mode; vm.run(state);
    const fb = new BigUint64Array(vm.FI.buffer);
    for (let i = 0; i < 8; i++) {
      assert.equal((BigInt(vm.M[2 * i + 1] >>> 0) << 32n) | BigInt(vm.M[2 * i] >>> 0), ref.r[i], `r${i} mode ${mode}`);
      assert.equal(fb[i], ref.f[i], `f${i} mode ${mode}`);
      assert.equal(fb[8 + i], ref.e[i], `e${i} mode ${mode}`);
    }
    assert.equal(vm.fprc, ref.fprc);
    assert.deepEqual(Array.from(vm.scratch), Array.from(sp));
  }
});
