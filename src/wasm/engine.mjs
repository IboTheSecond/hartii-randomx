// Hartii Labs RandomX - WebAssembly VM: per-thread hasher driving the JIT (src/wasm/jit.mjs).
import { RandomXVM, IMM, ZERO } from '../engine/vm.mjs';
import { compileBytes } from './jit.mjs';
import { THREAD_BASE, THREAD_SIZE, CTX_SIZE, C_PROG, C_A, C_STATE, C_BLAKE, C_INPUT, C_OUT, C_MISC, C_REGS, C_SS, C_DEC, C_ZERO } from './layout.mjs';

const PROGRAM_COUNT = 8;
export class WasmVM {
  /**
   * @param {object} rt  instantiated runtime exports
   * @param {WebAssembly.Memory} mem
   * @param {object} plan memoryPlan(...)
   * @param {number} thread thread index (selects the context + scratchpad)
   * @param {(item:number,out:number)=>void} ssItem dataset item generator (light mode) or null (full mode)
   */
  constructor(rt, mem, plan, thread, ssItem, mode = 'interp') {
    this.mode = mode;
    this.rt = rt; this.mem = mem; this.plan = plan;
    this.ctx = plan.threadBase(thread);
    this.spad = this.ctx + CTX_SIZE;
    this.light = !plan.full;
    this.dsb = plan.full ? plan.datasetBase : 0;
    this.iterations = 2048;
    this.u8 = new Uint8Array(mem.buffer);
    this.i32 = new Int32Array(mem.buffer);
    const dec = Object.create(RandomXVM.prototype);
    dec.prog = new Int32Array(mem.buffer, this.ctx + C_PROG, 544);
    dec.M = new Int32Array(IMM + 2 * 256 + 2);
    dec.op = new Uint8Array(256); dec.dstI = new Int32Array(256); dec.srcI = new Int32Array(256);
    dec.maskI = new Int32Array(256); dec.aux = new Int32Array(256);
    this.dec = dec;
    this.imports = { env: { mem, vaddR: rt.vaddR, vsubR: rt.vsubR, vmulR: rt.vmulR, vdivR: rt.vdivR, vsqrtR: rt.vsqrtR, ssItem: ssItem || (() => { throw new Error('no dataset generator'); }) } };
    this.stats = { prep: 0, run: 0, aes: 0, blake: 0, hashes: 0 }; // milliseconds per phase (cumulative)
  }

  runProgram() {
    const { rt, i32, ctx } = this;
    const P = this.dec.prog, w = ctx >> 2;
    // ---- header values ----
    const a = (ctx + C_A) >> 2;
    for (let e = 0; e < 8; e++) { const hi = P[2 * e + 1]; i32[a + 2 * e] = P[2 * e]; i32[a + 2 * e + 1] = (((hi >>> 27) + 1023) << 20) | (hi & 0xfffff); }
    const m = (ctx + C_MISC) >> 2;
    i32[m + 1] = P[16] & 0x7fffffc0; i32[m + 2] = P[20]; i32[m + 3] = (P[26] & 0x7ffff) * 64;
    i32[m + 4] = P[28] & 0x3fffff; i32[m + 5] = (0x300 | ((P[29] >>> 28) << 4)) << 20;
    i32[m + 6] = P[30] & 0x3fffff; i32[m + 7] = (0x300 | ((P[31] >>> 28) << 4)) << 20;
    const ar = P[24];
    const rr = [ar & 1, 2 + ((ar >> 1) & 1), 4 + ((ar >> 2) & 1), 6 + ((ar >> 3) & 1)];
    const t0 = performance.now();
    this.dec.decode();
    let t1;
    if (this.mode === 'jit') {
      const bytes = compileBytes(this.dec, rr, this.light);
      const inst = new WebAssembly.Instance(new WebAssembly.Module(bytes), this.imports);
      t1 = performance.now();
      inst.exports.run(ctx, this.spad, this.dsb, this.iterations);
    } else {
      this.writeDecoded(rr);
      t1 = performance.now();
      rt.execProgram(ctx, this.spad, this.dsb, this.iterations);
    }
    const t2 = performance.now();
    this.stats.prep += t1 - t0; this.stats.run += t2 - t1;
  }

  // Interpreter bytecode: 16 bytes per instruction, see rt_vm.mjs.
  writeDecoded(rr) {
    const { op, dstI, srcI, maskI, aux, M } = this.dec, i32 = this.i32, ctx = this.ctx;
    const D = (ctx + C_DEC) >> 2;
    for (let i = 0; i < 256; i++) {
      const o = op[i];
      let dst = ctx, src = ctx, mask = 0;
      if (o >= 17 && o <= 25) {
        dst = ctx + 64 + 8 * dstI[i];
        if (o === 18 || o === 20 || o === 23) src = ctx + 64 + 8 * srcI[i];
        else if (o === 19 || o === 21 || o === 24) { src = ctx + 4 * srcI[i]; mask = maskI[i]; }
      } else {
        dst = ctx + 4 * dstI[i];
        const s = srcI[i];
        src = ctx + (s < 16 ? 4 * s : s === ZERO ? C_ZERO : C_DEC + 24 * i + 16);
        if (o === 0) mask = aux[i];
        else if (o === 1 || o === 3 || o === 5 || o === 7 || o === 9 || o === 13 || o === 28) mask = maskI[i];
        else if (o === 26) { mask = maskI[i]; src = ctx + C_DEC + 24 * (aux[i] + 1); }
      }
      const q = D + 6 * i;
      i32[q] = o; i32[q + 1] = dst; i32[q + 2] = src; i32[q + 3] = mask; i32[q + 4] = M[IMM + 2 * i]; i32[q + 5] = M[IMM + 2 * i + 1];
    }
    i32[D + 6 * 256] = 30;
    const m = (ctx + C_MISC) >> 2;
    i32[m + 8] = 8 * rr[0]; i32[m + 9] = 8 * rr[1]; i32[m + 10] = 8 * rr[2]; i32[m + 11] = 8 * rr[3];
  }

  /** Hash `input` (Uint8Array, up to 4096 bytes); returns Uint8Array(32). */
  hash(input) {
    const { rt, u8, i32, ctx, stats } = this;
    const scr = ctx + C_BLAKE, st = ctx + C_STATE;
    u8.set(input, ctx + C_INPUT);
    let t = performance.now();
    rt.blake2b(ctx + C_INPUT, input.length, st, 64, scr);
    let t2 = performance.now(); stats.blake += t2 - t; t = t2;
    rt.aesFill1R(st, this.spad, 2097152);
    t2 = performance.now(); stats.aes += t2 - t; t = t2;
    i32[(ctx + C_MISC) >> 2] = 0; // fprc
    for (let chain = 0; chain < PROGRAM_COUNT; chain++) {
      rt.aesFill4R(st, ctx + C_PROG, 2176);
      this.runProgram();
      if (chain < PROGRAM_COUNT - 1) rt.blake2b(ctx + C_REGS, 256, st, 64, scr);
    }
    t = performance.now();
    rt.aesHash1R(this.spad, 2097152, ctx + C_A);
    t2 = performance.now(); stats.aes += t2 - t; t = t2;
    rt.blake2b(ctx + C_REGS, 256, ctx + C_OUT, 32, scr);
    stats.blake += performance.now() - t;
    stats.hashes++;
    return u8.slice(ctx + C_OUT, ctx + C_OUT + 32);
  }
}
