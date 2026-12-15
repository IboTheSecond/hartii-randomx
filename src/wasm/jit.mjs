// Hartii Labs RandomX - JIT: one RandomX program (256 instructions, 2048 iterations) becomes one WebAssembly function.
// Registers live in WASM locals (r0..r7 i64, f/e/a as v128 pairs). The decode step is the interpreter's own (src/engine/vm.mjs).
import { W, I32, I64, V128, modulePrefix, withSingleFunction } from './asm.mjs';
import { IMM, ZERO } from '../engine/vm.mjs';
import { C_REGS, C_F, C_E, C_A, C_MISC, C_SS } from './layout.mjs';

// ---- fixed module shape: imports then one function `run(ctx, spad, dsb, iters)` ----
const TY_RUN = 0, TY_BIN = 1, TY_UN = 2, TY_SS = 3;
const SPEC = {
  types: [
    { p: [I32, I32, I32, I32], r: [] },
    { p: [V128, V128, I32], r: [V128] },
    { p: [V128, I32], r: [V128] },
    { p: [I32, I32], r: [] },
  ],
  imports: [
    { m: 'env', n: 'mem', memory: { min: 1, max: 65536, shared: true } },
    { m: 'env', n: 'vaddR', func: TY_BIN }, { m: 'env', n: 'vsubR', func: TY_BIN }, { m: 'env', n: 'vmulR', func: TY_BIN },
    { m: 'env', n: 'vdivR', func: TY_BIN }, { m: 'env', n: 'vsqrtR', func: TY_UN }, { m: 'env', n: 'ssItem', func: TY_SS },
  ],
  funcs: [{ type: TY_RUN, locals: [], code: new Uint8Array(0) }],
  exports: [{ n: 'run', func: 6 }],
};
const F_ADD = 0, F_SUB = 1, F_MUL = 2, F_DIV = 3, F_SQRT = 4, F_SS = 5;
const PREFIX = modulePrefix(SPEC);
const LOCAL_GROUPS = [[8, I32], [13, I64], [15, V128]];

// locals
const CTX = 0, SPAD = 1, DSB = 2, ITERS = 3, SPA0 = 4, SPA1 = 5, MA = 6, MX = 7, IC = 8, FPRC = 9, TA = 10, DOFF = 11;
const R = (k) => 12 + k;
const T0 = 20, T1 = 21, T2 = 22, T3 = 23, T4 = 24;
const V = (slot) => 25 + slot; // 0..3 f, 4..7 e, 8..11 a
const TMPV = 37, EAND = 38, EOR = 39;
const BLOCK_V128 = 0x7b;

const scratchW = new W(1 << 15);
const body = new W(1 << 15);

// mulhu(tx, ty) -> pushes the high 64 bits; tx/ty are i64 locals
function emitMulhu(w, tx, ty) {
  const M32 = 0xffffffffn;
  // T2 = ll, T3 = lh, T4 = hl
  w.get(tx).i64c(M32).op('i64.and').get(ty).i64c(M32).op('i64.and').op('i64.mul').set(T2);          // ll
  w.get(tx).i64c(M32).op('i64.and').get(ty).i64c(32).op('i64.shr_u').op('i64.mul').set(T3);          // lh
  w.get(tx).i64c(32).op('i64.shr_u').get(ty).i64c(M32).op('i64.and').op('i64.mul').set(T4);          // hl
  w.get(T3).get(T2).i64c(32).op('i64.shr_u').op('i64.add').set(T3);                                  // w1 = lh + (ll>>32)
  w.get(T4).get(T3).i64c(M32).op('i64.and').op('i64.add').set(T4);                                   // w2 = hl + (w1 & M)
  w.get(tx).i64c(32).op('i64.shr_u').get(ty).i64c(32).op('i64.shr_u').op('i64.mul');                 // hh
  w.get(T3).i64c(32).op('i64.shr_u').op('i64.add');
  w.get(T4).i64c(32).op('i64.shr_u').op('i64.add');
}

/**
 * Generate the WebAssembly function body for the decoded program in `dec`.
 * dec: {op, dstI, srcI, maskI, aux (Int32Array/Uint8Array), M (Int32Array)}; light: call ssItem for dataset reads.
 */
function emitBody(w, dec, rr, light) {
  const { op, dstI, srcI, maskI, aux, M } = dec;
  const [rr0, rr1, rr2, rr3] = rr;
  // ---- prologue ----
  w.get(CTX).load('i32.load', C_MISC + 0).set(FPRC);
  w.get(CTX).load('i32.load', C_MISC + 4).set(MA);
  w.get(CTX).load('i32.load', C_MISC + 8).set(MX);
  w.get(CTX).load('i32.load', C_MISC + 12).set(DOFF);
  w.get(MX).set(SPA0); w.get(MA).set(SPA1);
  for (let k = 0; k < 4; k++) w.get(CTX).vload(C_A + 16 * k).set(V(8 + k));
  w.get(CTX).vload(C_MISC + 16).set(EOR);
  w.v128c64(0x00ffffffffffffffn, 0x00ffffffffffffffn).set(EAND);
  // loop start
  w.loop();
  // spAddr mix
  w.get(R(rr0)).get(R(rr1)).op('i64.xor').set(T0);
  w.get(SPA0).get(T0).op('i32.wrap_i64').op('i32.xor').i32c(0x1fffc0).op('i32.and').set(SPA0);
  w.get(SPA1).get(T0).i64c(32).op('i64.shr_u').op('i32.wrap_i64').op('i32.xor').i32c(0x1fffc0).op('i32.and').set(SPA1);
  // r ^= scratch[spA0 .. +64]
  w.get(SPAD).get(SPA0).op('i32.add').set(TA);
  for (let k = 0; k < 8; k++) w.get(R(k)).get(TA).load('i64.load', 8 * k).op('i64.xor').set(R(k));
  // f, e from scratch[spA1 .. +64]
  w.get(SPAD).get(SPA1).op('i32.add').set(TA);
  for (let k = 0; k < 4; k++) w.get(TA).vload64z(8 * k).simd('f64x2.convert_low_i32x4_s').set(V(k));
  for (let k = 0; k < 4; k++) w.get(TA).vload64z(32 + 8 * k).simd('f64x2.convert_low_i32x4_s').get(EAND).simd('v128.and').get(EOR).simd('v128.or').set(V(4 + k));

  // loop structure: CBRANCH i jumps to aux[i]+1
  const loopStart = new Uint8Array(257);
  for (let i = 0; i < 256; i++) if (op[i] === 26) loopStart[aux[i] + 1] = 1;

  const imm = (i) => [M[IMM + 2 * i], M[IMM + 2 * i + 1]];
  const pushSrc = (i) => { const s = srcI[i]; if (s < 16) w.get(R(s >> 1)); else { w.i64cLH(M[s], M[s + 1]); } };
  // push scratchpad base and return the constant offset to use with a load/store
  const memBase = (i, s, immLo) => {
    const mask = maskI[i];
    if (s === ZERO) { w.get(SPAD); return immLo & mask; }
    w.get(SPAD).get(R(s >> 1)).op('i32.wrap_i64').i32c(immLo).op('i32.add').i32c(mask).op('i32.and').op('i32.add');
    return 0;
  };
  const fop = (slotD, pushOperand, nearest, helper) => {
    pushOperand(); w.set(TMPV);
    w.get(FPRC).op('i32.eqz').if_(BLOCK_V128);
    w.get(V(slotD)).get(TMPV).simd(nearest);
    w.else_();
    w.get(V(slotD)).get(TMPV).get(FPRC).call(helper);
    w.end().set(V(slotD));
  };
  const memF = (i) => { // convert(load64z(scratch[(s + imm) & mask])) onto the stack
    const off = memBase(i, srcI[i], M[IMM + 2 * i]);
    w.vload64z(off).simd('f64x2.convert_low_i32x4_s');
  };

  for (let i = 0; i < 256; i++) {
    if (loopStart[i]) w.loop();
    const d = dstI[i] >> 1; let o = op[i]; if (process.env.HZ_NOFP && o >= 17 && o <= 25) o = 99; if (process.env.HZ_NOBR && o === 26) o = 99; if (process.env.HZ_NOMEM && (o===1||o===3||o===5||o===7||o===9||o===13||o===28)) o = 99;
    switch (o) {
      case 0: { // IADD_RS
        const sh = aux[i];
        w.get(R(d)).get(R(srcI[i] >> 1));
        if (sh) w.i64c(sh).op('i64.shl');
        w.op('i64.add');
        const [il, ih] = imm(i);
        if (il !== 0 || ih !== 0) w.i64cLH(il, ih).op('i64.add');
        w.set(R(d)); break;
      }
      case 1: case 3: case 5: case 13: { // IADD_M ISUB_M IMUL_M IXOR_M
        w.get(R(d));
        const off = memBase(i, srcI[i], M[IMM + 2 * i]);
        w.load('i64.load', off);
        w.op(o === 1 ? 'i64.add' : o === 3 ? 'i64.sub' : o === 5 ? 'i64.mul' : 'i64.xor').set(R(d)); break;
      }
      case 7: case 9: { // IMULH_M ISMULH_M
        const off = memBase(i, srcI[i], M[IMM + 2 * i]);
        w.load('i64.load', off).set(T1);
        w.get(R(d)).set(T0);
        emitMulhu(w, T0, T1);
        if (o === 9) { // signed correction
          w.get(T0).i64c(63).op('i64.shr_s').get(T1).op('i64.and').op('i64.sub');
          w.get(T1).i64c(63).op('i64.shr_s').get(T0).op('i64.and').op('i64.sub');
        }
        w.set(R(d)); break;
      }
      case 2: w.get(R(d)); pushSrc(i); w.op('i64.sub').set(R(d)); break;
      case 4: w.get(R(d)); pushSrc(i); w.op('i64.mul').set(R(d)); break;
      case 12: w.get(R(d)); pushSrc(i); w.op('i64.xor').set(R(d)); break;
      case 6: case 8: { // IMULH_R ISMULH_R
        w.get(R(d)).set(T0); pushSrc(i); w.set(T1);
        emitMulhu(w, T0, T1);
        if (o === 8) {
          w.get(T0).i64c(63).op('i64.shr_s').get(T1).op('i64.and').op('i64.sub');
          w.get(T1).i64c(63).op('i64.shr_s').get(T0).op('i64.and').op('i64.sub');
        }
        w.set(R(d)); break;
      }
      case 11: w.i64c(0).get(R(d)).op('i64.sub').set(R(d)); break;
      case 14: case 15: { // IROR_R IROL_R
        w.get(R(d));
        if (srcI[i] < 16) w.get(R(srcI[i] >> 1)); else w.i64c(M[srcI[i]] & 63);
        w.op(o === 14 ? 'i64.rotr' : 'i64.rotl').set(R(d)); break;
      }
      case 16: { const s = srcI[i] >> 1; w.get(R(d)).set(T0).get(R(s)).set(R(d)).get(T0).set(R(s)); break; }
      case 17: { const v = dstI[i] >> 1; w.get(V(v)).get(V(v)).shuffle([8, 9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 3, 4, 5, 6, 7]).set(V(v)); break; }
      case 18: fop(d, () => w.get(V(srcI[i] >> 1)), 'f64x2.add', F_ADD); break;
      case 19: fop(d, () => memF(i), 'f64x2.add', F_ADD); break;
      case 20: fop(d, () => w.get(V(srcI[i] >> 1)), 'f64x2.sub', F_SUB); break;
      case 21: fop(d, () => memF(i), 'f64x2.sub', F_SUB); break;
      case 22: w.get(V(d)).v128c64(0x80f0000000000000n, 0x80f0000000000000n).simd('v128.xor').set(V(d)); break;
      case 23: fop(d, () => w.get(V(srcI[i] >> 1)), 'f64x2.mul', F_MUL); break;
      case 24: fop(d, () => { memF(i); w.get(EAND).simd('v128.and').get(EOR).simd('v128.or'); }, 'f64x2.div', F_DIV); break;
      case 25: {
        w.get(FPRC).op('i32.eqz').if_(BLOCK_V128);
        w.get(V(d)).simd('f64x2.sqrt');
        w.else_();
        w.get(V(d)).get(FPRC).call(F_SQRT);
        w.end().set(V(d)); break;
      }
      case 26: { // CBRANCH
        w.get(R(d)).i64cLH(M[IMM + 2 * i], M[IMM + 2 * i + 1]).op('i64.add').tee(R(d));
        w.op('i32.wrap_i64').i32c(maskI[i]).op('i32.and').op('i32.eqz').br_if(0).end();
        break;
      }
      case 27: { if (process.env.HZ_NOCFR) break; // CFROUND
        w.get(R(srcI[i] >> 1)).i64c(M[IMM + 2 * i]).op('i64.rotr').op('i32.wrap_i64').i32c(3).op('i32.and').set(FPRC); break;
      }
      case 28: { // ISTORE
        const off = memBase(i, dstI[i], M[IMM + 2 * i]);
        w.get(R(srcI[i] >> 1)).store('i64.store', off); break;
      }
      default: break; // NOP
    }
  }
  // ---- end of iteration ----
  w.get(MX).get(R(rr2)).op('i32.wrap_i64').op('i32.xor').get(R(rr3)).op('i32.wrap_i64').op('i32.xor').i32c(0x7fffffc0).op('i32.and').set(MX);
  w.get(DOFF).get(MA).op('i32.add').set(TA);
  if (light) {
    w.get(TA).i32c(6).op('i32.shr_u').get(CTX).i32c(C_SS).op('i32.add').call(F_SS);
    w.get(CTX).i32c(C_SS).op('i32.add').set(TA);
  } else {
    w.get(DSB).get(TA).op('i32.add').set(TA);
  }
  for (let k = 0; k < 8; k++) w.get(R(k)).get(TA).load('i64.load', 8 * k).op('i64.xor').set(R(k));
  w.get(MA).set(TA).get(MX).set(MA).get(TA).set(MX);
  w.get(SPAD).get(SPA1).op('i32.add').set(TA);
  for (let k = 0; k < 8; k++) w.get(TA).get(R(k)).store('i64.store', 8 * k);
  w.get(SPAD).get(SPA0).op('i32.add').set(TA);
  for (let k = 0; k < 4; k++) w.get(V(k)).get(V(4 + k)).simd('v128.xor').set(V(k));
  for (let k = 0; k < 4; k++) w.get(TA).get(V(k)).vstore(16 * k);
  w.i32c(0).set(SPA0).i32c(0).set(SPA1);
  w.get(IC).i32c(1).op('i32.add').tee(IC).get(ITERS).op('i32.lt_u').br_if(0).end();
  // ---- epilogue ----
  for (let k = 0; k < 8; k++) w.get(CTX).get(R(k)).store('i64.store', C_REGS + 8 * k);
  for (let k = 0; k < 4; k++) w.get(CTX).get(V(k)).vstore(C_F + 16 * k);
  for (let k = 0; k < 4; k++) w.get(CTX).get(V(4 + k)).vstore(C_E + 16 * k);
  w.get(CTX).get(FPRC).store('i32.store', C_MISC + 0);
}

const asmScratch = new W(1 << 15);
/** Build the WebAssembly module bytes for a decoded program. */
export function compileBytes(dec, rr, light) {
  body.reset();
  emitBody(body, dec, rr, light);
  return withSingleFunction(PREFIX, LOCAL_GROUPS, body.result(), asmScratch);
}
export { PREFIX, LOCAL_GROUPS };
