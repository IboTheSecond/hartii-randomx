// Hartii Labs RandomX - WebAssembly engine facade used by the miner threads and the CLI.
// One shared memory (see layout.mjs) holds tables, per-thread state, the 256 MiB cache and the optional 2 GiB dataset.
import { argon2dSeedBlocks } from '../engine/argon2.mjs';
import { buildPrograms } from '../engine/randomx.mjs';
import { createMemory, instantiateRuntime, memoryPlan, wasmSupported } from './runtime.mjs';
import { buildSuperscalarModule } from './ss.mjs';
import { WasmVM } from './engine.mjs';
import { C_ARGON, CACHE_SIZE, DATASET_ITEMS } from './layout.mjs';

export { createMemory, memoryPlan, wasmSupported, DATASET_ITEMS };

export class WasmEngine {
  /** @param {WebAssembly.Memory} mem @param {object} plan memoryPlan(threads, full) @param {number} thread */
  constructor(mem, plan, thread = 0) {
    this.mem = mem; this.plan = plan; this.thread = thread;
    this.ss = null;
    this.rt = instantiateRuntime(mem, (item, out) => this.ss.item(item, out));
    this.vm = null;
  }
  get cacheWords() { return CACHE_SIZE / 4; }
  cacheView() { return new Int32Array(this.mem.buffer, this.plan.cacheBase, CACHE_SIZE / 4); }
  datasetView() { return new Int32Array(this.mem.buffer, this.plan.datasetBase, DATASET_ITEMS * 16); }

  /** Fill the shared 256 MiB cache for `key` (Uint8Array). Call on exactly one thread. */
  fillCache(key) {
    argon2dSeedBlocks(key, this.cacheView());
    this.rt.argonFill(this.plan.cacheBase, this.plan.threadBase(this.thread) + C_ARGON);
  }
  /** Build and instantiate the SuperscalarHash module for `key` (every thread, after the cache is filled). */
  prepareSeed(key) {
    const bytes = buildSuperscalarModule(buildPrograms(key), this.plan.cacheBase);
    this.ss = new WebAssembly.Instance(new WebAssembly.Module(bytes), { env: { mem: this.mem } }).exports;
    this.vm = null;
  }
  /** Compute dataset items [start, end) into the shared dataset. */
  fillDataset(start, end) { this.ss.fill(start, end, this.plan.datasetBase); }
  /** One 64-byte item (16 words) as an Int32Array copy. */
  datasetItem(i) {
    const out = this.plan.threadBase(this.thread) + 0x3100;
    this.ss.item(i, out);
    return new Int32Array(this.mem.buffer.slice(out, out + 64));
  }
  /** The thread's hasher (full mode when the plan has a dataset). */
  hasher(mode = 'interp') {
    if (this.vm && this.vm.mode !== mode) this.vm = null;
    if (!this.vm) this.vm = new WasmVM(this.rt, this.mem, this.plan, this.thread, (i, o) => this.ss.item(i, o), mode);
    return this.vm;
  }
}
