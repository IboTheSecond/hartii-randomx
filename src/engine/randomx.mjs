// Hartii Labs RandomX engine - public API (rx/0, Monero parameters).
import { argon2dFillCache, ARGON_MEMORY_BLOCKS } from './argon2.mjs';
import { Blake2Generator, generateSuperscalar, compileSuperscalar, initDatasetItem } from './superscalar.mjs';
import { RandomXVM } from './vm.mjs';

export const CACHE_WORDS = ARGON_MEMORY_BLOCKS * 256;
export const DATASET_ITEMS = (2147483648 + 33554368) / 64;     // 34078718
export const DATASET_WORDS = DATASET_ITEMS * 16;

/** Build the 8 SuperscalarHash programs for a seed key (cheap; each worker can do this itself). */
export function buildPrograms(key) {
  const gen = new Blake2Generator(key);
  const progs = [];
  for (let i = 0; i < 8; i++) progs.push(generateSuperscalar(gen));
  return progs;
}

/** Fill a cache (Int32Array / SharedArrayBuffer view of CACHE_WORDS) for the seed key. */
export function fillCache(key, mem, onProgress) { argon2dFillCache(key, mem, onProgress); }

/** Attach compiled programs to a filled cache memory. */
export function makeCache(key, mem) { return { mem, comp: compileSuperscalar(buildPrograms(key)) }; }

/** Compute dataset items [start, end) into dataset (Int32Array view, may be shared). */
export function fillDatasetRange(cache, dataset, start, end) {
  const s = new Int32Array(16);
  for (let i = start; i < end; i++) initDatasetItem(cache.mem, cache.comp, i, dataset, i * 16, s);
}

export { RandomXVM };

/** Convenience: light-mode single-thread hasher for a key. */
export function createLightHasher(key) {
  const mem = new Int32Array(CACHE_WORDS);
  fillCache(key, mem);
  const cache = makeCache(key, mem);
  const vm = new RandomXVM({ cache });
  return { vm, cache, hash: (input) => vm.hash(input) };
}
