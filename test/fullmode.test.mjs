// Full mode must give exactly the light-mode hash. The dataset is simulated lazily with a Proxy
// (items computed on first touch with the same function the worker threads use), so no 2 GiB is needed.
import test from 'node:test';
import assert from 'node:assert/strict';
import { RandomXVM, makeCache, CACHE_WORDS } from '../src/engine/randomx.mjs';
import { initDatasetItem } from '../src/engine/superscalar.mjs';
import { bytesToHex } from '../src/engine/util.mjs';

test('dataset-mode VM equals cache-mode VM', () => {
  const mem = new Int32Array(CACHE_WORDS); let x = 777;
  for (let i = 0; i < mem.length; i++) { x = (Math.imul(x, 1103515245) + 12345) | 0; mem[i] = x; }
  const cache = makeCache(new TextEncoder().encode('full vs light'), mem);
  const items = new Map(), st = new Int32Array(16);
  const dataset = new Proxy({}, {
    get(_, prop) {
      const idx = Number(prop), item = idx >>> 4;
      if (!items.has(item)) { const out = new Int32Array(16); initDatasetItem(mem, cache.comp, item, out, 0, st); items.set(item, out); }
      return items.get(item)[idx & 15];
    },
  });
  const light = new RandomXVM({ cache }), full = new RandomXVM({ dataset });
  light.iterations = full.iterations = 5;
  const input = new TextEncoder().encode('same hash both ways');
  assert.equal(bytesToHex(full.hash(input)), bytesToHex(light.hash(input)));
  assert.ok(items.size >= 30);
});
