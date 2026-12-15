// Hartii Labs RandomX - linear memory map shared by the main thread and all worker threads.
// One (shared) WebAssembly.Memory holds: AES tables, per-thread contexts + scratchpads, the cache and the dataset.
export const PAGE = 65536;
export const TE = 0;            // Te0..Te3, 4 x 1024 bytes
export const TD = 4096;         // Td0..Td3, 4 x 1024 bytes
export const THREAD_BASE = 0x10000;
export const CTX_SIZE = 0x10000;             // per-thread context block
export const SCRATCH_SIZE = 2 * 1024 * 1024;
export const THREAD_SIZE = CTX_SIZE + SCRATCH_SIZE;
// context block offsets (relative to the thread base)
export const C_REGS = 0;        // r[8] i64
export const C_F = 64;          // f0..f3 (v128 each)
export const C_E = 128;         // e0..e3
export const C_A = 192;         // a0..a3
export const C_PROG = 512;      // 2176 bytes program buffer
export const C_STATE = 0x1000;  // 64 bytes seed state
export const C_RF = 0x1040;     // 256 bytes register file for hashing
export const C_BLAKE = 0x1200;  // 512 bytes blake2b scratch
export const C_INPUT = 0x2000;  // hash input (blob), up to 4 KiB
export const C_OUT = 0x3000;    // 64 bytes hash output
export const C_SS = 0x3100;     // 64 bytes dataset item buffer (light mode)
export const C_SSSTATE = 0x3200;// 128 bytes superscalar state
export const C_MISC = 0x3400;   // i32 words: fprc +0, ma +4, mx +8, datasetOffset +12, e-or mask +16..31, rr byte offsets +32..47
export const C_ZERO = 0x3480;   // 8 zero bytes
export const C_DEC = 0x4000;    // decoded program for the interpreter: 257 entries x 16 bytes
export const CACHE_SIZE = 262144 * 1024;     // 256 MiB
export const DATASET_ITEMS = 34078718;
export const DATASET_SIZE = DATASET_ITEMS * 64;

export function memoryPlan(threads, full) {
  const threadBase = (t) => THREAD_BASE + t * THREAD_SIZE;
  const cacheBase = Math.ceil((THREAD_BASE + threads * THREAD_SIZE) / PAGE) * PAGE;
  const datasetBase = cacheBase + CACHE_SIZE;
  const end = full ? datasetBase + DATASET_SIZE : datasetBase;
  const pages = Math.ceil(end / PAGE);
  return { threads, full, threadBase, cacheBase, datasetBase: full ? datasetBase : 0, pages };
}
export const C_ARGON = 0x8000;  // 2 KiB scratch for Argon2 block filling
export const C_MODE = 0x3500;   // 6 v128 constants for branch-free directed rounding (see rt_vm.mjs)
