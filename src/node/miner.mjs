// Hartii Labs RandomX miner - multi-threaded miner driver (Node worker_threads + SharedArrayBuffer).
import { Worker } from 'node:worker_threads';
import { EventEmitter } from 'node:events';
import { CACHE_WORDS, DATASET_ITEMS, DATASET_WORDS } from '../engine/randomx.mjs';
import { parseTarget } from '../net/protocol.mjs';
import { createMemory, memoryPlan, wasmSupported, WasmEngine } from '../wasm/api.mjs';

const WORKER_URL = new URL('./worker.mjs', import.meta.url);

/**
 * Events: 'share' {jobId, nonce, result}, 'status' (string), 'hashrate' (H/s).
 * mode: 'full' (2 GiB dataset built once, fast hashing) or 'light' (256 MiB cache only, ~100x slower).
 */
export class Miner extends EventEmitter {
  /** engine: 'wasm' (default when supported) or 'js' (pure JavaScript reference engine). */
  constructor({ threads, mode = 'full', skipFill = false, engine, extraContexts = 0, vm = 'interp' }) {
    super();
    this.threads = threads;
    this.mode = mode;
    this.skipFill = skipFill; // timing runs only: leaves the dataset unfilled (hashes are NOT valid)
    this.full = mode === 'full';
    this.engine = engine || (wasmSupported() ? 'wasm' : 'js');
    this.cacheSab = null; this.datasetSab = null; this.mem = null;
    if (this.engine === 'wasm') {
      this.plan = memoryPlan(threads + extraContexts, this.full);
      this.mem = createMemory(this.plan);
    } else {
      this.cacheSab = new SharedArrayBuffer(CACHE_WORDS * 4);
      this.datasetSab = this.full ? new SharedArrayBuffer(DATASET_WORDS * 4) : null;
    }
    this.currentSeed = null;
    this.workers = [];
    this.rates = new Array(threads).fill(0);
    this.waiters = new Map();
    this.fillItems = 0;
    this.busy = false;
    this.pendingJob = null;
    for (let i = 0; i < threads; i++) {
      const w = new Worker(WORKER_URL, { workerData: { engine: this.engine, vm, mem: this.mem, threads: threads + extraContexts, full: this.full, cacheSab: this.cacheSab, datasetSab: this.datasetSab, threadIndex: i } });
      w.on('message', (m) => this.#onMsg(i, m));
      w.on('error', (e) => this.emit('error', e));
      this.workers.push(w);
    }
  }

  #onMsg(i, m) {
    if (m.type === 'share') { this.emit('share', m); return; }
    if (m.type === 'hashes') { this.rates[i] = m.ms > 0 ? (m.n * 1000) / m.ms : 0; return; }
    if (m.type === 'fillProgress') { this.fillItems += m.items; return; }
    const key = m.type + ':' + i;
    const w = this.waiters.get(key);
    if (w) { this.waiters.delete(key); w(m); }
  }

  #wait(type, i) { return new Promise((res) => this.waiters.set(type + ':' + i, res)); }
  #all(type, msgFn) {
    return Promise.all(this.workers.map((w, i) => { const p = this.#wait(type, i); w.postMessage(msgFn(i)); return p; }));
  }

  /** wasm engine only: a main-thread engine bound to the extra context (extraContexts >= 1), e.g. to verify hashes. */
  mainEngine() { return new WasmEngine(this.mem, this.plan, this.threads); }

  /** Int32Array view of the 256 MiB cache (either engine). */
  cacheView() { return this.mem ? new Int32Array(this.mem.buffer, this.plan.cacheBase, CACHE_WORDS) : new Int32Array(this.cacheSab); }

  hashrate() { return this.rates.reduce((a, b) => a + b, 0); }
  get datasetProgress() { return this.fillItems / DATASET_ITEMS; }

  /** Rebuild cache (and dataset in full mode) for a new seed hash (hex). Mining pauses meanwhile. */
  async setSeed(seedHex) {
    if (seedHex === this.currentSeed) return;
    this.busy = true;
    this.stop();
    this.emit('status', 'building cache (Argon2d, 256 MiB) for seed ' + seedHex.slice(0, 16) + '...');
    const t0 = Date.now();
    const w0 = this.#wait('cacheDone', 0);
    this.workers[0].postMessage({ type: 'cache', keyHex: seedHex });
    await w0;
    this.emit('status', 'cache ready in ' + ((Date.now() - t0) / 1000).toFixed(1) + ' s');
    await this.#all('programsDone', () => ({ type: 'programs', keyHex: seedHex }));
    if (this.full && !this.skipFill) {
      this.fillItems = 0;
      const t1 = Date.now();
      const per = Math.ceil(DATASET_ITEMS / this.threads);
      const timer = setInterval(() => this.emit('status', 'building dataset ' + (this.datasetProgress * 100).toFixed(0) + '% (' + ((Date.now() - t1) / 1000).toFixed(0) + ' s)'), 5000);
      await this.#all('filled', (i) => ({ type: 'fill', start: i * per, end: Math.min(DATASET_ITEMS, (i + 1) * per) }));
      clearInterval(timer);
      this.emit('status', 'dataset ready in ' + ((Date.now() - t1) / 1000).toFixed(0) + ' s');
    }
    await this.#all('readyDone', () => ({ type: 'ready', full: this.full }));
    this.currentSeed = seedHex;
    this.busy = false;
    if (this.pendingJob) { const j = this.pendingJob; this.pendingJob = null; this.setJob(j); }
  }

  /** Start hashing a job {jobId, blob (hex), target (hex)}. Threads interleave the 32-bit nonce space. */
  setJob(job) {
    if (this.busy) { this.pendingJob = job; return; }
    const target = parseTarget(job.target);
    this.workers.forEach((w, i) => w.postMessage({
      type: 'job', jobId: job.jobId, blobHex: job.blob, target: { hi: target.hi, lo: target.lo },
      nonceStart: Math.floor((i * 4294967296) / this.threads) >>> 0, step: 1,
    }));
  }

  stop() { for (const w of this.workers) { w.postMessage({ type: 'stop' }); } }
  async terminate() { await Promise.all(this.workers.map((w) => w.terminate())); }
}
