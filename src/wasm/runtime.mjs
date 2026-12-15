// Hartii Labs RandomX - WebAssembly runtime assembly: memory, the shared runtime module and per-thread instances.
import { sxModule } from './asm.mjs';
import { coreDefs, initTables } from './rt_core.mjs';
import { fpuDefs } from './rt_fpu.mjs';
import { vmDefs } from './rt_vm.mjs';
import { argonDefs } from './rt_argon.mjs';
import { I32 } from './asm.mjs';
import { PAGE, memoryPlan } from './layout.mjs';

let runtimeBytes = null;
export function runtimeModuleBytes() {
  if (!runtimeBytes) runtimeBytes = sxModule({ memory: { min: 1, max: 65536, shared: true }, imports: [{ n: 'ssItem', name: 'ssItem', params: [I32, I32] }], defs: [...coreDefs(), ...fpuDefs(), ...vmDefs(), ...argonDefs()] });
  return runtimeBytes;
}

/** True when this JS engine can run the wasm engine (SIMD + shared memory + bulk memory). */
export function wasmSupported() {
  try {
    const m = new WebAssembly.Memory({ initial: 1, maximum: 2, shared: true });
    if (!(m.buffer instanceof SharedArrayBuffer)) return false;
    // v128.const + drop via a tiny module
    const simd = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 22, 1, 20, 0, 253, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 11]);
    return WebAssembly.validate(simd);
  } catch { return false; }
}

/** Create the shared memory for a plan (main thread). Tables are written once. */
export function createMemory(plan) {
  const mem = new WebAssembly.Memory({ initial: plan.pages, maximum: plan.pages, shared: true });
  initTables(mem.buffer);
  return mem;
}

/** Instantiate the shared runtime module on a memory (each thread does this itself). */
export function instantiateRuntime(mem, ssItem) {
  const module = new WebAssembly.Module(runtimeModuleBytes());
  return new WebAssembly.Instance(module, { env: { mem, ssItem: ssItem || (() => { throw new Error('no dataset generator'); }) } }).exports;
}
export { memoryPlan, PAGE };
