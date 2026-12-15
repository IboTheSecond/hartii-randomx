// Hartii Labs RandomX - SuperscalarHash dataset item generator compiled to WebAssembly (one module per seed).
// The 8 programs for a key are unrolled into one straight-line function over i64 locals; the cache base is baked in.
import { W, I32, I64, buildModule } from './asm.mjs';
import { SSType as T } from '../engine/superscalar.mjs';
import { reciprocal } from '../engine/math64.mjs';

const ADDS = [9298411001130361340n, 12065312585734608966n, 9306329213124626780n, 5281919268842080866n, 10536153434571861004n, 3398623926847679864n, 9549104520008361294n];
const C_MUL = 0x5851f42d4c957f2dn;
const R = (k) => 4 + k;            // r0..r7 locals (after params idx, out and i32 locals rv, mo)
const RV = 2, MO = 3;

function mulhFn(signed) {
  const w = new W(512);
  // params x(0) y(1); locals ll(2) lh(3) hl(4) hh(5)
  const M = 0xffffffffn;
  w.get(0).i64c(M).op('i64.and').get(1).i64c(M).op('i64.and').op('i64.mul').set(2);
  w.get(0).i64c(M).op('i64.and').get(1).i64c(32).op('i64.shr_u').op('i64.mul').set(3);
  w.get(0).i64c(32).op('i64.shr_u').get(1).i64c(M).op('i64.and').op('i64.mul').set(4);
  w.get(3).get(2).i64c(32).op('i64.shr_u').op('i64.add').set(3);
  w.get(4).get(3).i64c(M).op('i64.and').op('i64.add').set(4);
  w.get(0).i64c(32).op('i64.shr_u').get(1).i64c(32).op('i64.shr_u').op('i64.mul').get(3).i64c(32).op('i64.shr_u').op('i64.add').get(4).i64c(32).op('i64.shr_u').op('i64.add');
  if (signed) {
    w.get(0).i64c(63).op('i64.shr_s').get(1).op('i64.and').op('i64.sub');
    w.get(1).i64c(63).op('i64.shr_s').get(0).op('i64.and').op('i64.sub');
  }
  return w.result().slice();
}

function instr(w, ins) {
  const d = R(ins.dst), s = R(ins.src);
  switch (ins.opcode) {
    case T.ISUB_R: w.get(d).get(s).op('i64.sub').set(d); break;
    case T.IXOR_R: w.get(d).get(s).op('i64.xor').set(d); break;
    case T.IADD_RS: { const sh = (ins.mod >> 2) & 3; w.get(d).get(s); if (sh) w.i64c(sh).op('i64.shl'); w.op('i64.add').set(d); break; }
    case T.IMUL_R: w.get(d).get(s).op('i64.mul').set(d); break;
    case T.IROR_C: w.get(d).i64c(ins.imm32 & 63).op('i64.rotr').set(d); break;
    case T.IADD_C7: case T.IADD_C8: case T.IADD_C9: { const il = ins.imm32 | 0; w.get(d).i64cLH(il, il < 0 ? -1 : 0).op('i64.add').set(d); break; }
    case T.IXOR_C7: case T.IXOR_C8: case T.IXOR_C9: { const il = ins.imm32 | 0; w.get(d).i64cLH(il, il < 0 ? -1 : 0).op('i64.xor').set(d); break; }
    case T.IMULH_R: w.get(d).get(s).call(0).set(d); break;
    case T.ISMULH_R: w.get(d).get(s).call(1).set(d); break;
    case T.IMUL_RCP: { const [rl, rh] = reciprocal(ins.imm32); w.get(d).i64cLH(rl, rh).op('i64.mul').set(d); break; }
    default: throw new Error('bad superscalar opcode ' + ins.opcode);
  }
}

/** progs: result of buildPrograms(key). Returns module bytes exporting item(idx, out) and fill(start, end, outBase). */
export function buildSuperscalarModule(progs, cacheBase) {
  const w = new W(1 << 16);
  // r0 = (idx + 1) * C ; r(i+1) = r0 ^ ADDS[i]
  w.get(0).i32c(1).op('i32.add').op('i64.extend_i32_u').i64c(C_MUL).op('i64.mul').set(R(0));
  for (let i = 0; i < 7; i++) w.get(R(0)).i64c(ADDS[i]).op('i64.xor').set(R(i + 1));
  w.get(0).set(RV);
  for (let p = 0; p < 8; p++) {
    w.get(RV).i32c(0x3fffff).op('i32.and').i32c(6).op('i32.shl').set(MO);
    for (const ins of progs[p].instrs) instr(w, ins);
    for (let k = 0; k < 8; k++) w.get(R(k)).get(MO).load('i64.load', cacheBase + 8 * k).op('i64.xor').set(R(k));
    w.get(R(progs[p].addressReg)).op('i32.wrap_i64').set(RV);
  }
  for (let k = 0; k < 8; k++) w.get(1).get(R(k)).store('i64.store', 8 * k);
  const itemCode = w.result().slice();
  const f = new W(256);
  // fill(start, end, outBase): locals i (3)
  f.get(0).set(3);
  f.block().loop();
  f.get(3).get(1).op('i32.ge_u').br_if(1);
  f.get(3).get(2).get(3).i32c(6).op('i32.shl').op('i32.add').call(2);
  f.get(3).i32c(1).op('i32.add').set(3);
  f.br(0).end().end();
  return buildModule({
    types: [{ p: [I64, I64], r: [I64] }, { p: [I32, I32], r: [] }, { p: [I32, I32, I32], r: [] }],
    imports: [{ m: 'env', n: 'mem', memory: { min: 1, max: 65536, shared: true } }],
    funcs: [
      { type: 0, locals: [[4, I64]], code: mulhFn(false) },
      { type: 0, locals: [[4, I64]], code: mulhFn(true) },
      { type: 1, locals: [[2, I32], [8, I64]], code: itemCode },
      { type: 2, locals: [[1, I32]], code: f.result().slice() },
    ],
    exports: [{ n: 'item', func: 2 }, { n: 'fill', func: 3 }],
  });
}
