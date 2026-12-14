// Official RandomX v1.2.1 vectors. Slow (two 256 MiB Argon2d fills): about 1-3 minutes.
import test from 'node:test';
import assert from 'node:assert/strict';
import { fillCache, makeCache, CACHE_WORDS, RandomXVM } from '../src/engine/randomx.mjs';
import { initDatasetItem } from '../src/engine/superscalar.mjs';
import { hexToBytes, bytesToHex } from '../src/engine/util.mjs';
import { HASH_VECTORS, CACHE_WORDS_000, DATASET_ITEMS_000 } from '../src/vectors.mjs';

const enc = new TextEncoder();
const caches = new Map();
function cacheFor(key) {
  if (!caches.has(key)) { const mem = new Int32Array(CACHE_WORDS); fillCache(enc.encode(key), mem); caches.set(key, makeCache(enc.encode(key), mem)); }
  return caches.get(key);
}

test('Argon2d cache words for "test key 000"', () => {
  const c = cacheFor('test key 000');
  const u = new BigUint64Array(c.mem.buffer, c.mem.byteOffset, c.mem.length / 2);
  for (const [i, exp] of CACHE_WORDS_000) assert.equal(u[i], exp, 'word ' + i);
});

test('dataset items for "test key 000"', () => {
  const c = cacheFor('test key 000');
  const out = new Int32Array(16), st = new Int32Array(16);
  for (const [item, exp] of DATASET_ITEMS_000) {
    initDatasetItem(c.mem, c.comp, item, out, 0, st);
    assert.equal((BigInt(out[1] >>> 0) << 32n) | BigInt(out[0] >>> 0), exp, 'item ' + item);
  }
});

for (const v of HASH_VECTORS) {
  test(`RandomX hash ${v.name} (key "${v.key}")`, () => {
    const vm = new RandomXVM({ cache: cacheFor(v.key) });
    const input = v.inputHex ? hexToBytes(v.inputHex) : enc.encode(v.input);
    assert.equal(bytesToHex(vm.hash(input)), v.hash);
  });
}
