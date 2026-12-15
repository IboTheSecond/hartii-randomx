// Hartii Labs RandomX - startup self-check of the WebAssembly engine against official RandomX vectors.
// The wasm engine is only used when this passes; otherwise the miner falls back to the pure JavaScript engine.
import { WasmEngine, createMemory, memoryPlan, wasmSupported } from './api.mjs';
import { HASH_VECTORS, CACHE_WORDS_000, DATASET_ITEMS_000 } from '../vectors.mjs';
import { hexToBytes, bytesToHex } from '../engine/util.mjs';

/** Returns {ok, ms, reason}. Takes about 3 to 5 seconds (one Argon2d fill and one light-mode hash). */
export function wasmSelfCheck() {
  const t0 = Date.now();
  if (!wasmSupported()) return { ok: false, ms: 0, reason: 'WebAssembly SIMD or shared memory not available' };
  try {
    const enc = new TextEncoder();
    const plan = memoryPlan(1, false);
    const eng = new WasmEngine(createMemory(plan), plan, 0);
    const key = enc.encode('test key 000');
    eng.fillCache(key);
    const u = new BigUint64Array(eng.mem.buffer, plan.cacheBase, eng.cacheWords / 2);
    for (const [i, e] of CACHE_WORDS_000) if (u[i] !== e) return { ok: false, ms: Date.now() - t0, reason: 'cache word ' + i + ' mismatch' };
    eng.prepareSeed(key);
    for (const [item, e] of DATASET_ITEMS_000) {
      const it = eng.datasetItem(item);
      if (((BigInt(it[1] >>> 0) << 32n) | BigInt(it[0] >>> 0)) !== e) return { ok: false, ms: Date.now() - t0, reason: 'dataset item ' + item + ' mismatch' };
    }
    const vm = eng.hasher();
    for (const v of HASH_VECTORS.filter((x) => x.key === 'test key 000').slice(0, 2)) {
      const input = v.inputHex ? hexToBytes(v.inputHex) : enc.encode(v.input);
      if (bytesToHex(vm.hash(input)) !== v.hash) return { ok: false, ms: Date.now() - t0, reason: 'hash ' + v.name + ' mismatch' };
    }
    return { ok: true, ms: Date.now() - t0, reason: '' };
  } catch (e) {
    return { ok: false, ms: Date.now() - t0, reason: String(e && e.message || e) };
  }
}
