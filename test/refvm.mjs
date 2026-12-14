// Slow, literal BigInt reference interpreter used only by tests (differential check against the fast VM).
import { addR, subR, mulR, divR, sqrtR } from '../src/engine/fpu.mjs';
import { reciprocal } from '../src/engine/math64.mjs';

const MASK = (1n << 64n) - 1n;
const sext = (x) => BigInt.asUintN(64, BigInt(x | 0));
const rotr = (x, n) => { n = BigInt(n & 63); return ((x >> n) | (x << (64n - n))) & MASK; };
const rotl = (x, n) => rotr(x, (64 - (n & 63)) & 63);
const umulh = (a, b) => (a * b) >> 64n;
const smulh = (a, b) => BigInt.asUintN(64, (BigInt.asIntN(64, a) * BigInt.asIntN(64, b)) >> 64n);

const buf = new ArrayBuffer(8);
const f64 = new Float64Array(buf), u64 = new BigUint64Array(buf);
const toBits = (x) => { f64[0] = x; return u64[0]; };
const fromBits = (b) => { u64[0] = b; return f64[0]; };

const FREQ = [16, 7, 16, 7, 16, 4, 4, 1, 4, 1, 8, 2, 15, 5, 8, 2, 4, 4, 16, 5, 16, 5, 6, 32, 4, 6, 25, 1, 16, 0];
const NAMES = ['IADD_RS', 'IADD_M', 'ISUB_R', 'ISUB_M', 'IMUL_R', 'IMUL_M', 'IMULH_R', 'IMULH_M', 'ISMULH_R', 'ISMULH_M', 'IMUL_RCP', 'INEG_R', 'IXOR_R', 'IXOR_M', 'IROR_R', 'IROL_R', 'ISWAP_R', 'FSWAP_R', 'FADD_R', 'FADD_M', 'FSUB_R', 'FSUB_M', 'FSCAL_R', 'FMUL_R', 'FDIV_M', 'FSQRT_R', 'CBRANCH', 'CFROUND', 'ISTORE', 'NOP'];
const NAME_OF = [];
{ let p = 0; FREQ.forEach((f, t) => { for (let i = 0; i < f; i++) NAME_OF[p++] = NAMES[t]; }); }

/** Execute one program. prog: Int32Array(544) (128B config + 256 instr). sp: Int32Array scratchpad (shared, mutated).
 *  readDataset(addr) -> BigInt[8]. Returns {r, f, e, a} (BigInt bit patterns) and new fprc. */
export function refRun(prog, sp, readDataset, fprc, iterations = 2048, FP = { addR, subR, mulR, divR, sqrtR }) {
  const q = (i) => (BigInt(prog[2 * i] >>> 0)) | (BigInt(prog[2 * i + 1] >>> 0) << 32n);
  const a = [];
  for (let i = 0; i < 4; i++) for (let h = 0; h < 2; h++) {
    const e = q(2 * i + h);
    const exp = ((e >> 59n) + 1023n) & 0x7ffn;
    a.push((exp << 52n) | (e & ((1n << 52n) - 1n)));
  }
  let ma = Number(q(8) & 0xffffffffn) & 0x7fffffc0, mx = Number(q(10) & 0xffffffffn);
  const ar = Number(q(12) & 15n);
  const rr = [ar & 1, 2 + ((ar >> 1) & 1), 4 + ((ar >> 2) & 1), 6 + ((ar >> 3) & 1)];
  const dsetOff = Number(q(13) % 524288n) * 64;
  const eMask = [14, 15].map((i) => { const e = q(i); return (e & 0x3fffffn) | ((0x300n | ((e >> 60n) << 4n)) << 52n); });
  const ins = [];
  for (let i = 0; i < 256; i++) {
    const w = prog[32 + 2 * i] >>> 0;
    ins.push({ op: NAME_OF[w & 255], dst: (w >>> 8) & 255, src: (w >>> 16) & 255, mod: w >>> 24, imm: prog[33 + 2 * i] >>> 0 });
  }
  const r = new Array(8).fill(0n);
  let f = [0, 0, 0, 0, 0, 0, 0, 0], e = [0, 0, 0, 0, 0, 0, 0, 0]; // doubles lo,hi per reg
  const A = a.map(fromBits);
  const ld64 = (addr) => BigInt(sp[addr >> 2] >>> 0) | (BigInt(sp[(addr >> 2) + 1] >>> 0) << 32n);
  const st64 = (addr, v) => { sp[addr >> 2] = Number(v & 0xffffffffn) | 0; sp[(addr >> 2) + 1] = Number(v >> 32n) | 0; };
  const cvt = (addr) => [sp[addr >> 2], sp[(addr >> 2) + 1]];
  const maskE = (d) => d.map((x, k) => fromBits((toBits(x) & ((1n << 56n) - 1n)) | eMask[k]));
  // compile-time info
  const usage = new Array(8).fill(-1);
  const comp = ins.map((x, i) => {
    const o = { ...x, i };
    const dst = x.dst % 8, src = x.src % 8;
    o.dst8 = dst; o.src8 = src;
    o.memMask = (x.mod % 4) ? 16376 : 262136;
    switch (x.op) {
      case 'IADD_RS': o.shift = (x.mod >> 2) % 4; o.immv = dst === 5 ? sext(x.imm) : 0n; usage[dst] = i; break;
      case 'IADD_M': case 'ISUB_M': case 'IMUL_M': case 'IMULH_M': case 'ISMULH_M': case 'IXOR_M':
        o.immv = sext(x.imm); if (src === dst) { o.useZero = true; o.memMask = 2097144; } usage[dst] = i; break;
      case 'ISUB_R': case 'IMUL_R': case 'IXOR_R': o.immv = sext(x.imm); o.useImm = src === dst; usage[dst] = i; break;
      case 'IROR_R': case 'IROL_R': o.immv = BigInt(x.imm); o.useImm = src === dst; usage[dst] = i; break;
      case 'IMULH_R': case 'ISMULH_R': case 'INEG_R': usage[dst] = i; break;
      case 'IMUL_RCP': {
        const d = x.imm;
        if (d !== 0 && (d & (d - 1)) !== 0) { const [l, h] = reciprocal(d); o.immv = BigInt(l >>> 0) | (BigInt(h >>> 0) << 32n); o.op = 'IMUL_RCPX'; usage[dst] = i; } else o.op = 'NOP';
        break;
      }
      case 'ISWAP_R': if (src === dst) o.op = 'NOP'; else { usage[dst] = i; usage[src] = i; } break;
      case 'CBRANCH': {
        o.target = usage[dst];
        const shift = BigInt((x.mod >> 4) + 8);
        let imm = sext(x.imm) | (1n << shift);
        imm &= ~(1n << (shift - 1n));
        o.immv = BigInt.asUintN(64, imm); o.cmask = 255n << shift;
        for (let j = 0; j < 8; j++) usage[j] = i;
        break;
      }
      case 'CFROUND': o.immv = BigInt(x.imm & 63); break;
      case 'ISTORE': o.immv = sext(x.imm); o.memMask = (x.mod >> 4) < 14 ? ((x.mod % 4) ? 16376 : 262136) : 2097144; break;
      case 'FADD_M': case 'FSUB_M': case 'FDIV_M': o.immv = sext(x.imm); break;
      default: break;
    }
    return o;
  });
  let spAddr0 = mx, spAddr1 = ma, fxor = null;
  const lo32 = (x) => Number(x & 0xffffffffn);
  for (let ic = 0; ic < iterations; ic++) {
    const mix = r[rr[0]] ^ r[rr[1]];
    spAddr0 = ((spAddr0 ^ lo32(mix)) >>> 0) & 0x1fffc0;
    spAddr1 = ((spAddr1 ^ lo32(mix >> 32n)) >>> 0) & 0x1fffc0;
    for (let i = 0; i < 8; i++) r[i] ^= ld64(spAddr0 + 8 * i);
    for (let i = 0; i < 4; i++) { const c = cvt(spAddr1 + 8 * i); f[2 * i] = c[0]; f[2 * i + 1] = c[1]; }
    for (let i = 0; i < 4; i++) { const c = maskE(cvt(spAddr1 + 8 * (4 + i))); e[2 * i] = c[0]; e[2 * i + 1] = c[1]; }
    for (let pc = 0; pc < 256; pc++) {
      const o = comp[pc];
      const d = o.dst8, s = o.src8;
      const srcv = () => (o.useImm ? o.immv : r[s]);
      const addrM = () => lo32(((o.useZero ? 0n : r[s]) + o.immv) & MASK) & o.memMask;
      const dstF = (k) => k; // doubles index helper
      switch (o.op) {
        case 'IADD_RS': r[d] = (r[d] + (((r[s] << BigInt(o.shift)) & MASK)) + o.immv) & MASK; break;
        case 'IADD_M': r[d] = (r[d] + ld64(addrM())) & MASK; break;
        case 'ISUB_R': r[d] = (r[d] - srcv()) & MASK; break;
        case 'ISUB_M': r[d] = (r[d] - ld64(addrM())) & MASK; break;
        case 'IMUL_R': r[d] = (r[d] * srcv()) & MASK; break;
        case 'IMUL_RCPX': r[d] = (r[d] * o.immv) & MASK; break;
        case 'IMUL_M': r[d] = (r[d] * ld64(addrM())) & MASK; break;
        case 'IMULH_R': r[d] = umulh(r[d], r[s]); break;
        case 'IMULH_M': r[d] = umulh(r[d], ld64(addrM())); break;
        case 'ISMULH_R': r[d] = smulh(r[d], r[s]); break;
        case 'ISMULH_M': r[d] = smulh(r[d], ld64(addrM())); break;
        case 'INEG_R': r[d] = (-r[d]) & MASK; break;
        case 'IXOR_R': r[d] ^= srcv(); break;
        case 'IXOR_M': r[d] ^= ld64(addrM()); break;
        case 'IROR_R': r[d] = rotr(r[d], Number(srcv() & 63n)); break;
        case 'IROL_R': r[d] = rotl(r[d], Number(srcv() & 63n)); break;
        case 'ISWAP_R': { const t = r[d]; r[d] = r[s]; r[s] = t; break; }
        case 'FSWAP_R': { const k = o.dst8; const arr = k < 4 ? f : e; const j = (k % 4) * 2; const t = arr[j]; arr[j] = arr[j + 1]; arr[j + 1] = t; break; }
        case 'FADD_R': { const j = (o.dst % 4) * 2, k = (o.src % 4) * 2; f[j] = FP.addR(f[j], A[k], fprc); f[j + 1] = FP.addR(f[j + 1], A[k + 1], fprc); break; }
        case 'FADD_M': { const j = (o.dst % 4) * 2; const c = cvt(addrM()); f[j] = FP.addR(f[j], c[0], fprc); f[j + 1] = FP.addR(f[j + 1], c[1], fprc); break; }
        case 'FSUB_R': { const j = (o.dst % 4) * 2, k = (o.src % 4) * 2; f[j] = FP.subR(f[j], A[k], fprc); f[j + 1] = FP.subR(f[j + 1], A[k + 1], fprc); break; }
        case 'FSUB_M': { const j = (o.dst % 4) * 2; const c = cvt(addrM()); f[j] = FP.subR(f[j], c[0], fprc); f[j + 1] = FP.subR(f[j + 1], c[1], fprc); break; }
        case 'FSCAL_R': { const j = (o.dst % 4) * 2; f[j] = fromBits(toBits(f[j]) ^ 0x80F0000000000000n); f[j + 1] = fromBits(toBits(f[j + 1]) ^ 0x80F0000000000000n); break; }
        case 'FMUL_R': { const j = (o.dst % 4) * 2, k = (o.src % 4) * 2; e[j] = FP.mulR(e[j], A[k], fprc); e[j + 1] = FP.mulR(e[j + 1], A[k + 1], fprc); break; }
        case 'FDIV_M': { const j = (o.dst % 4) * 2; const c = maskE(cvt(addrM())); e[j] = FP.divR(e[j], c[0], fprc); e[j + 1] = FP.divR(e[j + 1], c[1], fprc); break; }
        case 'FSQRT_R': { const j = (o.dst % 4) * 2; e[j] = FP.sqrtR(e[j], fprc); e[j + 1] = FP.sqrtR(e[j + 1], fprc); break; }
        case 'CBRANCH': {
          r[d] = (r[d] + o.immv) & MASK;
          if ((r[d] & o.cmask) === 0n) pc = o.target;
          break;
        }
        case 'CFROUND': fprc = Number(rotr(r[s], Number(o.immv)) % 4n); break;
        case 'ISTORE': st64(lo32(((r[d] + o.immv) & MASK)) & o.memMask, r[s]); break;
        default: break;
      }
    }
    mx = ((mx ^ lo32(r[rr[2]]) ^ lo32(r[rr[3]])) >>> 0) & 0x7fffffc0;
    const item = readDataset(dsetOff + ma);
    for (let i = 0; i < 8; i++) r[i] ^= item[i];
    const t = mx; mx = ma; ma = t;
    for (let i = 0; i < 8; i++) st64(spAddr1 + 8 * i, r[i]);
    // keep the xor result as raw bits: it may be a NaN pattern, which a JS Number would canonicalize
    fxor = f.map((x, i) => toBits(x) ^ toBits(e[i]));
    for (let i = 0; i < 8; i++) { sp[(spAddr0 >> 2) + 2 * i] = Number(fxor[i] & 0xffffffffn) | 0; sp[(spAddr0 >> 2) + 2 * i + 1] = Number(fxor[i] >> 32n) | 0; }
    spAddr0 = 0; spAddr1 = 0;
  }
  return { r, f: fxor, e: e.map(toBits), a, fprc };
}
