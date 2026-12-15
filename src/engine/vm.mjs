// Hartii Labs RandomX engine - the RandomX virtual machine (bytecode interpreter).
// Written from the RandomX specification. 64-bit integers are (lo, hi) Int32 pairs.
import { blake2b } from './blake2b.mjs';
import { fillAes1Rx4, fillAes4Rx4, hashAes1Rx4 } from './aes.mjs';
import { mulhU, mulhS, mulLo, hiWord, reciprocal } from './math64.mjs';
import { addR, subR, mulR, divR, sqrtR } from './fpu.mjs';
import { initDatasetItem } from './superscalar.mjs';

export const PROGRAM_SIZE = 256, PROGRAM_ITERATIONS = 2048, PROGRAM_COUNT = 8;
const SCRATCH_WORDS = 2097152 / 4;
const L1_MASK = 16376, L2_MASK = 262136, L3_MASK = 2097144, L3_MASK64 = 0x1fffc0;
const CACHE_LINE_ALIGN_MASK = 0x7fffffc0;
const DATASET_EXTRA_ITEMS_MASK = 0x7ffff; // DatasetExtraItems + 1 == 2^19

// Instruction type numbering follows the spec's frequency order.
const FREQ = [16, 7, 16, 7, 16, 4, 4, 1, 4, 1, 8, 2, 15, 5, 8, 2, 4, 4, 16, 5, 16, 5, 6, 32, 4, 6, 25, 1, 16, 0];
const LUT = new Uint8Array(256);
(function () { let p = 0; for (let t = 0; t < FREQ.length; t++) for (let i = 0; i < FREQ[t]; i++) LUT[p++] = t; })();
const T = {
  IADD_RS: 0, IADD_M: 1, ISUB_R: 2, ISUB_M: 3, IMUL_R: 4, IMUL_M: 5, IMULH_R: 6, IMULH_M: 7, ISMULH_R: 8, ISMULH_M: 9,
  IMUL_RCP: 10, INEG_R: 11, IXOR_R: 12, IXOR_M: 13, IROR_R: 14, IROL_R: 15, ISWAP_R: 16, FSWAP_R: 17, FADD_R: 18,
  FADD_M: 19, FSUB_R: 20, FSUB_M: 21, FSCAL_R: 22, FMUL_R: 23, FDIV_M: 24, FSQRT_R: 25, CBRANCH: 26, CFROUND: 27,
  ISTORE: 28, NOP: 29,
};

// M = integer registers (words 0..15), then per-instruction 64-bit immediates at 16+2i, then a zero slot.
const IMM = 16;
const ZERO = IMM + 2 * PROGRAM_SIZE;
const MEM_WORDS = ZERO + 2;
// F = doubles: f[k] at 2k,2k+1 ; e[k] at 8+2k,9+2k ; a[k] at 16+2k,17+2k.

export class RandomXVM {
  /** @param {{cache?: {mem: Int32Array, comp: object}, dataset?: Int32Array}} src  light: cache, full: dataset */
  constructor(src) {
    this.cache = src.cache || null;
    this.dataset = src.dataset || null;
    this.scratch = new Int32Array(SCRATCH_WORDS);
    this.M = new Int32Array(MEM_WORDS);
    const fb = new ArrayBuffer(24 * 8);
    this.F = new Float64Array(fb);
    this.FI = new Int32Array(fb);
    this.prog = new Int32Array(32 + PROGRAM_SIZE * 2);
    this.op = new Uint8Array(PROGRAM_SIZE);
    this.dstI = new Int32Array(PROGRAM_SIZE);
    this.srcI = new Int32Array(PROGRAM_SIZE);
    this.maskI = new Int32Array(PROGRAM_SIZE);
    this.aux = new Int32Array(PROGRAM_SIZE);
    this.itemTmp = new Int32Array(16);
    this.itemState = new Int32Array(16);
    this.regFile = new Int32Array(64);
    const db = new ArrayBuffer(16);
    this.dv = new Float64Array(db);
    this.dvI = new Int32Array(db);
    this.fprc = 0;
    this.iterations = PROGRAM_ITERATIONS; // tests may lower this
  }

  /** Hash an input (Uint8Array); returns Uint8Array(32). */
  hash(input) {
    const h0 = blake2b(input, 64);
    const state = new Int32Array(16);
    state.set(new Int32Array(h0.buffer, h0.byteOffset, 16));
    fillAes1Rx4(state, this.scratch, 0, 2097152);
    this.fprc = 0;
    for (let chain = 0; chain < PROGRAM_COUNT; chain++) {
      this.run(state);
      if (chain < PROGRAM_COUNT - 1) {
        this.packRegs();
        const hh = blake2b(new Uint8Array(this.regFile.buffer), 64);
        state.set(new Int32Array(hh.buffer, hh.byteOffset, 16));
      }
    }
    const a = new Int32Array(16);
    hashAes1Rx4(this.scratch, 0, 2097152, a);
    this.packRegs();
    this.regFile.set(a, 48);
    return blake2b(new Uint8Array(this.regFile.buffer), 32);
  }

  // Register file layout used for hashing: r[8], f[4], e[4], a[4] (little endian, lo then hi).
  packRegs() {
    const rf = this.regFile, M = this.M, FI = this.FI;
    for (let i = 0; i < 16; i++) rf[i] = M[i];
    for (let i = 0; i < 16; i++) rf[16 + i] = FI[i];
    for (let i = 0; i < 16; i++) rf[32 + i] = FI[16 + i];
    for (let i = 0; i < 16; i++) rf[48 + i] = FI[32 + i];
  }

  // Decode the 256 program instructions into the flat arrays used by the interpreter.
  decode() {
    const P = this.prog, M = this.M, op = this.op, dstI = this.dstI, srcI = this.srcI, maskI = this.maskI, aux = this.aux;
    const usage = new Int32Array(8).fill(-1);
    for (let i = 0; i < PROGRAM_SIZE; i++) {
      const w = P[32 + 2 * i], imm32 = P[33 + 2 * i];
      const type = LUT[w & 255];
      const dst = ((w >> 8) & 255) & 7, src8 = ((w >> 16) & 255) & 7, dst4 = ((w >> 8) & 255) & 3, src4 = ((w >> 16) & 255) & 3;
      const mod = w >>> 24;
      const il = imm32 | 0, ih = il >> 31;
      const memMask = (mod & 3) ? L1_MASK : L2_MASK;
      M[IMM + 2 * i] = 0; M[IMM + 2 * i + 1] = 0;
      let opc = type;
      switch (type) {
        case T.IADD_RS:
          dstI[i] = 2 * dst; srcI[i] = 2 * src8; aux[i] = (mod >> 2) & 3;
          if (dst === 5) { M[IMM + 2 * i] = il; M[IMM + 2 * i + 1] = ih; }
          usage[dst] = i; break;
        case T.IADD_M: case T.ISUB_M: case T.IMUL_M: case T.IMULH_M: case T.ISMULH_M: case T.IXOR_M:
          dstI[i] = 2 * dst; M[IMM + 2 * i] = il; M[IMM + 2 * i + 1] = ih;
          if (src8 !== dst) { srcI[i] = 2 * src8; maskI[i] = memMask; } else { srcI[i] = ZERO; maskI[i] = L3_MASK; }
          usage[dst] = i; break;
        case T.ISUB_R: case T.IMUL_R: case T.IXOR_R:
          dstI[i] = 2 * dst;
          if (src8 !== dst) srcI[i] = 2 * src8; else { srcI[i] = IMM + 2 * i; M[IMM + 2 * i] = il; M[IMM + 2 * i + 1] = ih; }
          usage[dst] = i; break;
        case T.IMULH_R: case T.ISMULH_R:
          dstI[i] = 2 * dst; srcI[i] = 2 * src8; usage[dst] = i; break;
        case T.IMUL_RCP: {
          const d = imm32 >>> 0;
          if (d !== 0 && ((d & (d - 1)) >>> 0) !== 0) {
            opc = T.IMUL_R; dstI[i] = 2 * dst; srcI[i] = IMM + 2 * i;
            const [rl, rh] = reciprocal(d);
            M[IMM + 2 * i] = rl; M[IMM + 2 * i + 1] = rh;
            usage[dst] = i;
          } else opc = T.NOP;
          break;
        }
        case T.INEG_R: dstI[i] = 2 * dst; usage[dst] = i; break;
        case T.IROR_R: case T.IROL_R:
          dstI[i] = 2 * dst;
          if (src8 !== dst) srcI[i] = 2 * src8; else { srcI[i] = IMM + 2 * i; M[IMM + 2 * i] = il; M[IMM + 2 * i + 1] = 0; }
          usage[dst] = i; break;
        case T.ISWAP_R:
          if (src8 !== dst) { dstI[i] = 2 * dst; srcI[i] = 2 * src8; usage[dst] = i; usage[src8] = i; } else opc = T.NOP;
          break;
        case T.FSWAP_R: { const d = ((w >> 8) & 255) & 7; dstI[i] = d < 4 ? 2 * d : 8 + 2 * (d - 4); break; }
        case T.FADD_R: case T.FSUB_R: dstI[i] = 2 * dst4; srcI[i] = 16 + 2 * src4; break;
        case T.FADD_M: case T.FSUB_M:
          dstI[i] = 2 * dst4; srcI[i] = 2 * src8; maskI[i] = memMask; M[IMM + 2 * i] = il; M[IMM + 2 * i + 1] = ih; break;
        case T.FSCAL_R: dstI[i] = 2 * dst4; break;
        case T.FMUL_R: dstI[i] = 8 + 2 * dst4; srcI[i] = 16 + 2 * src4; break;
        case T.FDIV_M:
          dstI[i] = 8 + 2 * dst4; srcI[i] = 2 * src8; maskI[i] = memMask; M[IMM + 2 * i] = il; M[IMM + 2 * i + 1] = ih; break;
        case T.FSQRT_R: dstI[i] = 8 + 2 * dst4; break;
        case T.CBRANCH: {
          dstI[i] = 2 * dst; aux[i] = usage[dst];
          const shift = (mod >> 4) + 8;
          M[IMM + 2 * i] = (il | (1 << shift)) & ~(1 << (shift - 1)); M[IMM + 2 * i + 1] = ih;
          maskI[i] = 255 << shift;
          for (let j = 0; j < 8; j++) usage[j] = i;
          break;
        }
        case T.CFROUND: srcI[i] = 2 * src8; M[IMM + 2 * i] = imm32 & 63; break;
        case T.ISTORE:
          dstI[i] = 2 * dst; srcI[i] = 2 * src8; M[IMM + 2 * i] = il; M[IMM + 2 * i + 1] = ih;
          maskI[i] = (mod >> 4) < 14 ? memMask : L3_MASK; break;
        default: opc = T.NOP;
      }
      op[i] = opc;
    }
  }

  /** Generate, decode and execute one program from the 64-byte seed state. */
  run(state) {
    const P = this.prog;
    fillAes4Rx4(state, P, 0, 128 + PROGRAM_SIZE * 8);
    const F = this.F, FI = this.FI, M = this.M;
    // ---- initialize ----
    for (let e = 0; e < 8; e++) {
      const lo = P[2 * e], hi = P[2 * e + 1];
      FI[32 + 2 * e] = lo;
      FI[33 + 2 * e] = (((hi >>> 27) + 1023) << 20) | (hi & 0xfffff);
    }
    let ma = P[16] & CACHE_LINE_ALIGN_MASK;
    let mx = P[20];
    const ar = P[24];
    const rr0 = ar & 1, rr1 = 2 + ((ar >> 1) & 1), rr2 = 4 + ((ar >> 2) & 1), rr3 = 6 + ((ar >> 3) & 1);
    const datasetOffset = (P[26] & DATASET_EXTRA_ITEMS_MASK) * 64;
    const eLo0 = P[28] & 0x3fffff, eHi0 = (0x300 | ((P[29] >>> 28) << 4)) << 20;
    const eLo1 = P[30] & 0x3fffff, eHi1 = (0x300 | ((P[31] >>> 28) << 4)) << 20;

    this.decode();

    const op = this.op, dstI = this.dstI, srcI = this.srcI, maskI = this.maskI, aux = this.aux;
    const sp = this.scratch;
    const dv = this.dv, dvI = this.dvI;
    for (let i = 0; i < 16; i++) M[i] = 0;
    let fprc = this.fprc;
    let spAddr0 = mx, spAddr1 = ma;
    const dset = this.dataset;
    for (let ic = 0; ic < this.iterations; ic++) {
      const mixLo = M[rr0 * 2] ^ M[rr1 * 2], mixHi = M[rr0 * 2 + 1] ^ M[rr1 * 2 + 1];
      spAddr0 = (spAddr0 ^ mixLo) & L3_MASK64;
      spAddr1 = (spAddr1 ^ mixHi) & L3_MASK64;
      let w = spAddr0 >> 2;
      for (let i = 0; i < 16; i++) M[i] ^= sp[w + i];
      w = spAddr1 >> 2;
      for (let j = 0; j < 8; j++) F[j] = sp[w + j];
      for (let j = 0; j < 8; j += 2) {
        const lo = 2 * (8 + j), hi = lo + 2;
        F[8 + j] = sp[w + 8 + j]; F[9 + j] = sp[w + 9 + j];
        FI[lo + 1] = (FI[lo + 1] & 0x00ffffff) | eHi0; FI[lo] |= eLo0;
        FI[hi + 1] = (FI[hi + 1] & 0x00ffffff) | eHi1; FI[hi] |= eLo1;
      }
      for (let pc = 0; pc < PROGRAM_SIZE; pc++) {
        const d = dstI[pc], s = srcI[pc];
        switch (op[pc]) {
          case 0: { // IADD_RS
            const sh = aux[pc];
            const sl = M[s] << sh, shh = (M[s + 1] << sh) | ((M[s] >>> 1) >>> (31 - sh));
            const t = (M[d] >>> 0) + (sl >>> 0) + (M[IMM + 2 * pc] >>> 0);
            M[d + 1] = (M[d + 1] + shh + M[IMM + 2 * pc + 1] + ((t / 4294967296) | 0)) | 0; M[d] = t | 0;
            break;
          }
          case 1: { // IADD_M
            const a = ((M[s] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            const t = (M[d] >>> 0) + (sp[a] >>> 0);
            M[d + 1] = (M[d + 1] + sp[a + 1] + ((t / 4294967296) | 0)) | 0; M[d] = t | 0;
            break;
          }
          case 2: { // ISUB_R
            const t = (M[d] >>> 0) - (M[s] >>> 0);
            M[d + 1] = (M[d + 1] - M[s + 1] - (t < 0 ? 1 : 0)) | 0; M[d] = t | 0;
            break;
          }
          case 3: { // ISUB_M
            const a = ((M[s] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            const t = (M[d] >>> 0) - (sp[a] >>> 0);
            M[d + 1] = (M[d + 1] - sp[a + 1] - (t < 0 ? 1 : 0)) | 0; M[d] = t | 0;
            break;
          }
          case 4: M[d] = mulLo(M[d], M[d + 1], M[s], M[s + 1]); M[d + 1] = hiWord(); break; // IMUL_R / IMUL_RCP
          case 5: { // IMUL_M
            const a = ((M[s] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            M[d] = mulLo(M[d], M[d + 1], sp[a], sp[a + 1]); M[d + 1] = hiWord();
            break;
          }
          case 6: M[d] = mulhU(M[d], M[d + 1], M[s], M[s + 1]); M[d + 1] = hiWord(); break;
          case 7: {
            const a = ((M[s] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            M[d] = mulhU(M[d], M[d + 1], sp[a], sp[a + 1]); M[d + 1] = hiWord();
            break;
          }
          case 8: M[d] = mulhS(M[d], M[d + 1], M[s], M[s + 1]); M[d + 1] = hiWord(); break;
          case 9: {
            const a = ((M[s] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            M[d] = mulhS(M[d], M[d + 1], sp[a], sp[a + 1]); M[d + 1] = hiWord();
            break;
          }
          case 11: { // INEG_R
            const l = M[d];
            M[d + 1] = (~M[d + 1] + (l === 0 ? 1 : 0)) | 0; M[d] = (-l) | 0;
            break;
          }
          case 12: M[d] ^= M[s]; M[d + 1] ^= M[s + 1]; break; // IXOR_R
          case 13: { // IXOR_M
            const a = ((M[s] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            M[d] ^= sp[a]; M[d + 1] ^= sp[a + 1];
            break;
          }
          case 14: case 15: { // IROR_R / IROL_R
            let n = M[s] & 63;
            if (op[pc] === 15) n = (64 - n) & 63;
            if (n === 0) break;
            const l = M[d], h = M[d + 1];
            if (n < 32) { M[d] = (l >>> n) | (h << (32 - n)); M[d + 1] = (h >>> n) | (l << (32 - n)); }
            else if (n === 32) { M[d] = h; M[d + 1] = l; }
            else { const m = n - 32; M[d] = (h >>> m) | (l << (32 - m)); M[d + 1] = (l >>> m) | (h << (32 - m)); }
            break;
          }
          case 16: { // ISWAP_R
            const l = M[d], h = M[d + 1];
            M[d] = M[s]; M[d + 1] = M[s + 1]; M[s] = l; M[s + 1] = h;
            break;
          }
          case 17: { const t = F[d]; F[d] = F[d + 1]; F[d + 1] = t; break; } // FSWAP_R (NaN-safe enough: values are finite)
          case 18: // FADD_R
            if (fprc === 0) { F[d] += F[s]; F[d + 1] += F[s + 1]; }
            else { F[d] = addR(F[d], F[s], fprc); F[d + 1] = addR(F[d + 1], F[s + 1], fprc); }
            break;
          case 19: { // FADD_M
            const a = ((M[s] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            if (fprc === 0) { F[d] += sp[a]; F[d + 1] += sp[a + 1]; }
            else { F[d] = addR(F[d], sp[a], fprc); F[d + 1] = addR(F[d + 1], sp[a + 1], fprc); }
            break;
          }
          case 20: // FSUB_R
            if (fprc === 0) { F[d] -= F[s]; F[d + 1] -= F[s + 1]; }
            else { F[d] = subR(F[d], F[s], fprc); F[d + 1] = subR(F[d + 1], F[s + 1], fprc); }
            break;
          case 21: { // FSUB_M
            const a = ((M[s] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            if (fprc === 0) { F[d] -= sp[a]; F[d + 1] -= sp[a + 1]; }
            else { F[d] = subR(F[d], sp[a], fprc); F[d + 1] = subR(F[d + 1], sp[a + 1], fprc); }
            break;
          }
          case 22: FI[2 * d + 1] ^= 0x80f00000; FI[2 * d + 3] ^= 0x80f00000; break; // FSCAL_R
          case 23: // FMUL_R
            if (fprc === 0) { F[d] *= F[s]; F[d + 1] *= F[s + 1]; }
            else { F[d] = mulR(F[d], F[s], fprc); F[d + 1] = mulR(F[d + 1], F[s + 1], fprc); }
            break;
          case 24: { // FDIV_M
            const a = ((M[s] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            dv[0] = sp[a]; dv[1] = sp[a + 1];
            dvI[1] = (dvI[1] & 0x00ffffff) | eHi0; dvI[0] |= eLo0;
            dvI[3] = (dvI[3] & 0x00ffffff) | eHi1; dvI[2] |= eLo1;
            if (fprc === 0) { F[d] /= dv[0]; F[d + 1] /= dv[1]; }
            else { F[d] = divR(F[d], dv[0], fprc); F[d + 1] = divR(F[d + 1], dv[1], fprc); }
            break;
          }
          case 25: // FSQRT_R
            if (fprc === 0) { F[d] = Math.sqrt(F[d]); F[d + 1] = Math.sqrt(F[d + 1]); }
            else { F[d] = sqrtR(F[d], fprc); F[d + 1] = sqrtR(F[d + 1], fprc); }
            break;
          case 26: { // CBRANCH
            const t = (M[d] >>> 0) + (M[IMM + 2 * pc] >>> 0);
            M[d + 1] = (M[d + 1] + M[IMM + 2 * pc + 1] + ((t / 4294967296) | 0)) | 0; M[d] = t | 0;
            if ((M[d] & maskI[pc]) === 0) pc = aux[pc];
            break;
          }
          case 27: { // CFROUND
            const n = M[IMM + 2 * pc], l = M[s], h = M[s + 1];
            let r;
            if (n === 0) r = l;
            else if (n < 32) r = (l >>> n) | (h << (32 - n));
            else if (n === 32) r = h;
            else r = (h >>> (n - 32)) | (l << (64 - n));
            fprc = r & 3;
            break;
          }
          case 28: { // ISTORE
            const a = ((M[d] + M[IMM + 2 * pc]) & maskI[pc]) >> 2;
            sp[a] = M[s]; sp[a + 1] = M[s + 1];
            break;
          }
          default: break; // NOP
        }
      }
      // ---- end of iteration ----
      mx = (mx ^ M[rr2 * 2] ^ M[rr3 * 2]) & CACHE_LINE_ALIGN_MASK;
      const addr = datasetOffset + ma;
      if (dset) {
        const dw = addr >>> 2;
        for (let i = 0; i < 16; i++) M[i] ^= dset[dw + i];
      } else {
        initDatasetItem(this.cache.mem, this.cache.comp, addr >>> 6, this.itemTmp, 0, this.itemState);
        for (let i = 0; i < 16; i++) M[i] ^= this.itemTmp[i];
      }
      const tm = mx; mx = ma; ma = tm;
      w = spAddr1 >> 2;
      for (let i = 0; i < 16; i++) sp[w + i] = M[i];
      w = spAddr0 >> 2;
      for (let i = 0; i < 16; i++) { FI[i] ^= FI[16 + i]; sp[w + i] = FI[i]; }
      spAddr0 = 0; spAddr1 = 0;
    }
    this.fprc = fprc;
  }
}

// Decoder layout, shared with the WebAssembly JIT (src/wasm/jit.mjs).
export { IMM, ZERO, L1_MASK, L2_MASK, L3_MASK };
