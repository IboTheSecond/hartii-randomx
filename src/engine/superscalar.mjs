// Hartii Labs RandomX engine - SuperscalarHash program generator (RandomX spec section 6).
// Written from the specification; no third-party code. Programs are plain JS objects.
import { blake2b } from './blake2b.mjs';

export const SSType = {
  ISUB_R: 0, IXOR_R: 1, IADD_RS: 2, IMUL_R: 3, IROR_C: 4, IADD_C7: 5, IXOR_C7: 6, IADD_C8: 7,
  IXOR_C8: 8, IADD_C9: 9, IXOR_C9: 10, IMULH_R: 11, ISMULH_R: 12, IMUL_RCP: 13, INVALID: -1,
};
const T = SSType;

export class Blake2Generator {
  constructor(seed, nonce = 0) {
    this.data = new Uint8Array(64);
    this.data.set(seed.subarray(0, Math.min(seed.length, 60)));
    new DataView(this.data.buffer).setUint32(60, nonce, true);
    this.idx = 64;
  }
  check(n) {
    if (this.idx + n > 64) { this.data.set(blake2b(this.data, 64)); this.idx = 0; }
  }
  getByte() { this.check(1); return this.data[this.idx++]; }
  getUInt32() {
    this.check(4);
    const v = new DataView(this.data.buffer).getUint32(this.idx, true);
    this.idx += 4;
    return v;
  }
}

const P0 = 1, P1 = 2, P5 = 4, P01 = 3, P05 = 5, P015 = 7;
const mop = (name, size, latency = 0, uop1 = 0, uop2 = 0, dependent = false) => ({ name, size, latency, uop1, uop2, dependent });
const M = {
  Add_rr: mop('add r,r', 3, 1, P015), Sub_rr: mop('sub r,r', 3, 1, P015), Xor_rr: mop('xor r,r', 3, 1, P015),
  Imul_r: mop('imul r', 3, 4, P1, P5), Mul_r: mop('mul r', 3, 4, P1, P5), Mov_rr: mop('mov r,r', 3),
  Lea_sib: mop('lea', 4, 1, P01), Imul_rr: mop('imul r,r', 4, 3, P1), Ror_ri: mop('ror r,i', 4, 1, P05),
  Add_ri: mop('add r,i', 7, 1, P015), Xor_ri: mop('xor r,i', 7, 1, P015), Mov_ri64: mop('mov rax,i64', 10, 1, P015),
};
const isSimple = (m) => m.uop2 === 0;
const isEliminated = (m) => m.uop1 === 0;

function info(name, type, ops, srcOp, resultOp = 0, dstOp = 0) {
  let latency = 0;
  for (const o of ops) latency += o.latency;
  if (ops.length === 1) latency = ops[0].latency;
  return { name, type, ops, latency, srcOp, resultOp, dstOp };
}
const I = {
  ISUB_R: info('ISUB_R', T.ISUB_R, [M.Sub_rr], 0),
  IXOR_R: info('IXOR_R', T.IXOR_R, [M.Xor_rr], 0),
  IADD_RS: info('IADD_RS', T.IADD_RS, [M.Lea_sib], 0),
  IMUL_R: info('IMUL_R', T.IMUL_R, [M.Imul_rr], 0),
  IROR_C: info('IROR_C', T.IROR_C, [M.Ror_ri], -1),
  IADD_C7: info('IADD_C7', T.IADD_C7, [M.Add_ri], -1),
  IXOR_C7: info('IXOR_C7', T.IXOR_C7, [M.Xor_ri], -1),
  IADD_C8: info('IADD_C8', T.IADD_C8, [M.Add_ri], -1),
  IXOR_C8: info('IXOR_C8', T.IXOR_C8, [M.Xor_ri], -1),
  IADD_C9: info('IADD_C9', T.IADD_C9, [M.Add_ri], -1),
  IXOR_C9: info('IXOR_C9', T.IXOR_C9, [M.Xor_ri], -1),
  IMULH_R: info('IMULH_R', T.IMULH_R, [M.Mov_rr, M.Mul_r, M.Mov_rr], -999, 1, 0),
  ISMULH_R: info('ISMULH_R', T.ISMULH_R, [M.Mov_rr, M.Imul_r, M.Mov_rr], -999, 1, 0),
  IMUL_RCP: info('IMUL_RCP', T.IMUL_RCP, [M.Mov_ri64, { ...M.Imul_rr, dependent: true }], -1, 1, 1),
  NOP: { name: 'NOP', type: T.INVALID, ops: [], latency: 0, srcOp: 0, resultOp: 0, dstOp: 0 },
};
// IMULH_R / ISMULH_R: srcOp = 1, dstOp = 0, resultOp = 1 (as in the reference table)
I.IMULH_R.srcOp = 1; I.ISMULH_R.srcOp = 1;

const mkBuf = (name, index, counts) => ({ name, index, counts });
const B484 = mkBuf('4,8,4', 0, [4, 8, 4]);
const B7333 = mkBuf('7,3,3,3', 1, [7, 3, 3, 3]);
const B3733 = mkBuf('3,7,3,3', 2, [3, 7, 3, 3]);
const B493 = mkBuf('4,9,3', 3, [4, 9, 3]);
const B4444 = mkBuf('4,4,4,4', 4, [4, 4, 4, 4]);
const B3310 = mkBuf('3,3,10', 5, [3, 3, 10]);
const DEFAULT_BUFFERS = [B484, B7333, B3733, B493];
const DEFAULT_BUF = { name: 'default', index: -1, counts: [] };

function fetchNext(instrType, cycle, mulCount, gen) {
  if (instrType === T.IMULH_R || instrType === T.ISMULH_R) return B3310;
  if (mulCount < cycle + 1) return B4444;
  if (instrType === T.IMUL_RCP) return (gen.getByte() & 1) ? B484 : B493;
  return DEFAULT_BUFFERS[gen.getByte() & 3];
}

const SLOT_3 = [I.ISUB_R, I.IXOR_R];
const SLOT_3L = [I.ISUB_R, I.IXOR_R, I.IMULH_R, I.ISMULH_R];
const SLOT_4 = [I.IROR_C, I.IADD_RS];
const SLOT_7 = [I.IXOR_C7, I.IADD_C7];
const SLOT_8 = [I.IXOR_C8, I.IADD_C8];
const SLOT_9 = [I.IXOR_C9, I.IADD_C9];

const isZeroOrPowerOf2 = (x) => ((x & (x - 1)) >>> 0) === 0;
const REG_NEEDS_DISPLACEMENT = 5;

function selectRegister(avail, gen) {
  if (avail.length === 0) return -1;
  const index = avail.length > 1 ? gen.getUInt32() % avail.length : 0;
  return avail[index];
}

class SSInstr {
  constructor(inf) { this.info = inf; this.src = -1; this.dst = -1; this.mod = 0; this.imm32 = 0; this.opGroup = T.INVALID; this.opGroupPar = -1; this.canReuse = false; this.groupParIsSource = false; }
  createForSlot(gen, slotSize, fetchType, isLast) {
    switch (slotSize) {
      case 3: this.create(isLast ? SLOT_3L[gen.getByte() & 3] : SLOT_3[gen.getByte() & 1], gen); break;
      case 4: if (fetchType === 4 && !isLast) this.create(I.IMUL_R, gen); else this.create(SLOT_4[gen.getByte() & 1], gen); break;
      case 7: this.create(SLOT_7[gen.getByte() & 1], gen); break;
      case 8: this.create(SLOT_8[gen.getByte() & 1], gen); break;
      case 9: this.create(SLOT_9[gen.getByte() & 1], gen); break;
      case 10: this.create(I.IMUL_RCP, gen); break;
      default: throw new Error('bad slot');
    }
  }
  create(inf, gen) {
    this.info = inf;
    this.src = this.dst = -1; this.canReuse = this.groupParIsSource = false;
    switch (inf.type) {
      case T.ISUB_R: this.mod = 0; this.imm32 = 0; this.opGroup = T.IADD_RS; this.groupParIsSource = true; break;
      case T.IXOR_R: this.mod = 0; this.imm32 = 0; this.opGroup = T.IXOR_R; this.groupParIsSource = true; break;
      case T.IADD_RS: this.mod = gen.getByte(); this.imm32 = 0; this.opGroup = T.IADD_RS; this.groupParIsSource = true; break;
      case T.IMUL_R: this.mod = 0; this.imm32 = 0; this.opGroup = T.IMUL_R; this.groupParIsSource = true; break;
      case T.IROR_C:
        this.mod = 0;
        do { this.imm32 = gen.getByte() & 63; } while (this.imm32 === 0);
        this.opGroup = T.IROR_C; this.opGroupPar = -1; break;
      case T.IADD_C7: case T.IADD_C8: case T.IADD_C9:
        this.mod = 0; this.imm32 = gen.getUInt32(); this.opGroup = T.IADD_C7; this.opGroupPar = -1; break;
      case T.IXOR_C7: case T.IXOR_C8: case T.IXOR_C9:
        this.mod = 0; this.imm32 = gen.getUInt32(); this.opGroup = T.IXOR_C7; this.opGroupPar = -1; break;
      case T.IMULH_R: this.canReuse = true; this.mod = 0; this.imm32 = 0; this.opGroup = T.IMULH_R; this.opGroupPar = gen.getUInt32(); break;
      case T.ISMULH_R: this.canReuse = true; this.mod = 0; this.imm32 = 0; this.opGroup = T.ISMULH_R; this.opGroupPar = gen.getUInt32(); break;
      case T.IMUL_RCP:
        this.mod = 0;
        do { this.imm32 = gen.getUInt32(); } while (isZeroOrPowerOf2(this.imm32));
        this.opGroup = T.IMUL_RCP; this.opGroupPar = -1; break;
      default: break;
    }
  }
  selectDestination(cycle, allowChainedMul, registers, gen) {
    const avail = [];
    for (let i = 0; i < 8; i++) {
      const r = registers[i];
      if (r.latency <= cycle && (this.canReuse || i !== this.src) &&
          (allowChainedMul || this.opGroup !== T.IMUL_R || r.lastOpGroup !== T.IMUL_R) &&
          (r.lastOpGroup !== this.opGroup || r.lastOpPar !== this.opGroupPar) &&
          (this.info.type !== T.IADD_RS || i !== REG_NEEDS_DISPLACEMENT)) avail.push(i);
    }
    this.dst = selectRegister(avail, gen);
    return this.dst >= 0;
  }
  selectSource(cycle, registers, gen) {
    const avail = [];
    for (let i = 0; i < 8; i++) if (registers[i].latency <= cycle) avail.push(i);
    if (avail.length === 2 && this.info.type === T.IADD_RS) {
      if (avail[0] === REG_NEEDS_DISPLACEMENT || avail[1] === REG_NEEDS_DISPLACEMENT) {
        this.opGroupPar = this.src = REG_NEEDS_DISPLACEMENT;
        return true;
      }
    }
    this.src = selectRegister(avail, gen);
    if (this.src >= 0) {
      if (this.groupParIsSource) this.opGroupPar = this.src;
      return true;
    }
    return false;
  }
  getType() { return this.info.type; }
}

const RANDOMX_SUPERSCALAR_LATENCY = 170;
const CYCLE_MAP_SIZE = RANDOMX_SUPERSCALAR_LATENCY + 4;
const LOOK_FORWARD_CYCLES = 4;
const MAX_THROWAWAY_COUNT = 256;
const SUPERSCALAR_MAX_SIZE = 3 * RANDOMX_SUPERSCALAR_LATENCY + 2;

function scheduleUop(commit, uop, portBusy, cycle) {
  for (; cycle < CYCLE_MAP_SIZE; cycle++) {
    if ((uop & P5) !== 0 && !portBusy[cycle * 3 + 2]) { if (commit) portBusy[cycle * 3 + 2] = uop; return cycle; }
    if ((uop & P0) !== 0 && !portBusy[cycle * 3 + 0]) { if (commit) portBusy[cycle * 3 + 0] = uop; return cycle; }
    if ((uop & P1) !== 0 && !portBusy[cycle * 3 + 1]) { if (commit) portBusy[cycle * 3 + 1] = uop; return cycle; }
  }
  return -1;
}

function scheduleMop(commit, m, portBusy, cycle, depCycle) {
  if (m.dependent) cycle = Math.max(cycle, depCycle);
  if (isEliminated(m)) return cycle;
  if (isSimple(m)) return scheduleUop(commit, m.uop1, portBusy, cycle);
  for (; cycle < CYCLE_MAP_SIZE; cycle++) {
    const c1 = scheduleUop(false, m.uop1, portBusy, cycle);
    const c2 = scheduleUop(false, m.uop2, portBusy, cycle);
    if (c1 >= 0 && c1 === c2) {
      if (commit) { scheduleUop(true, m.uop1, portBusy, c1); scheduleUop(true, m.uop2, portBusy, c2); }
      return c1;
    }
  }
  return -1;
}

const isMultiplication = (t) => t === T.IMUL_R || t === T.IMULH_R || t === T.ISMULH_R || t === T.IMUL_RCP;

/** Generate one SuperscalarHash program from the generator. Returns {instrs, addressReg, ...}. */
export function generateSuperscalar(gen) {
  const portBusy = new Int32Array(CYCLE_MAP_SIZE * 3);
  const registers = [];
  for (let i = 0; i < 8; i++) registers.push({ latency: 0, lastOpGroup: T.INVALID, lastOpPar: -1 });
  const prog = [];
  let decodeBuffer = DEFAULT_BUF;
  let cur = new SSInstr(I.NOP);
  let macroOpIndex = 0, codeSize = 0, macroOpCount = 0, cycle = 0, depCycle = 0, retireCycle = 0;
  let portsSaturated = false, programSize = 0, mulCount = 0, throwAwayCount = 0;
  let decodeCycle;
  for (decodeCycle = 0; decodeCycle < RANDOMX_SUPERSCALAR_LATENCY && !portsSaturated && programSize < SUPERSCALAR_MAX_SIZE; decodeCycle++) {
    decodeBuffer = fetchNext(cur.getType(), decodeCycle, mulCount, gen);
    let bufferIndex = 0;
    while (bufferIndex < decodeBuffer.counts.length) {
      const topCycle = cycle;
      if (macroOpIndex >= cur.info.ops.length) {
        if (portsSaturated || programSize >= SUPERSCALAR_MAX_SIZE) break;
        cur.createForSlot(gen, decodeBuffer.counts[bufferIndex], decodeBuffer.index, decodeBuffer.counts.length === bufferIndex + 1);
        macroOpIndex = 0;
      }
      const m = cur.info.ops[macroOpIndex];
      let scheduleCycle = scheduleMop(false, m, portBusy, cycle, depCycle);
      if (scheduleCycle < 0) { portsSaturated = true; break; }
      if (macroOpIndex === cur.info.srcOp) {
        let forward;
        for (forward = 0; forward < LOOK_FORWARD_CYCLES && !cur.selectSource(scheduleCycle, registers, gen); forward++) { scheduleCycle++; cycle++; }
        if (forward === LOOK_FORWARD_CYCLES) {
          if (throwAwayCount < MAX_THROWAWAY_COUNT) { throwAwayCount++; macroOpIndex = cur.info.ops.length; continue; }
          cur = new SSInstr(I.NOP);
          break;
        }
      }
      if (macroOpIndex === cur.info.dstOp) {
        let forward;
        for (forward = 0; forward < LOOK_FORWARD_CYCLES && !cur.selectDestination(scheduleCycle, throwAwayCount > 0, registers, gen); forward++) { scheduleCycle++; cycle++; }
        if (forward === LOOK_FORWARD_CYCLES) {
          if (throwAwayCount < MAX_THROWAWAY_COUNT) { throwAwayCount++; macroOpIndex = cur.info.ops.length; continue; }
          cur = new SSInstr(I.NOP);
          break;
        }
      }
      throwAwayCount = 0;
      scheduleCycle = scheduleMop(true, m, portBusy, scheduleCycle, scheduleCycle);
      if (scheduleCycle < 0) { portsSaturated = true; break; }
      depCycle = scheduleCycle + m.latency;
      if (macroOpIndex === cur.info.resultOp) {
        const ri = registers[cur.dst];
        retireCycle = depCycle;
        ri.latency = retireCycle;
        ri.lastOpGroup = cur.opGroup;
        ri.lastOpPar = cur.opGroupPar;
      }
      codeSize += m.size;
      bufferIndex++; macroOpIndex++; macroOpCount++;
      if (scheduleCycle >= RANDOMX_SUPERSCALAR_LATENCY) portsSaturated = true;
      cycle = topCycle;
      if (macroOpIndex >= cur.info.ops.length) {
        prog.push({ opcode: cur.getType(), dst: cur.dst, src: cur.src >= 0 ? cur.src : cur.dst, mod: cur.mod, imm32: cur.imm32 >>> 0 });
        programSize++;
        mulCount += isMultiplication(cur.getType()) ? 1 : 0;
      }
    }
    cycle++;
  }
  // ASIC latency -> address register
  const asic = new Int32Array(8);
  for (const ins of prog) {
    const latDst = asic[ins.dst] + 1;
    const latSrc = ins.dst !== ins.src ? asic[ins.src] + 1 : 0;
    asic[ins.dst] = Math.max(latDst, latSrc);
  }
  let asicMax = 0, addressReg = 0;
  for (let i = 0; i < 8; i++) if (asic[i] > asicMax) { asicMax = asic[i]; addressReg = i; }
  return { instrs: prog, addressReg };
}

/** Serialise program instructions as 8-byte RandomX Instruction structs (for hashing in tests). */
export function programBytes(prog) {
  const out = new Uint8Array(prog.instrs.length * 8);
  const dv = new DataView(out.buffer);
  prog.instrs.forEach((x, i) => {
    out[i * 8] = x.opcode; out[i * 8 + 1] = x.dst; out[i * 8 + 2] = x.src; out[i * 8 + 3] = x.mod;
    dv.setUint32(i * 8 + 4, x.imm32 >>> 0, true);
  });
  return out;
}

// ---------------------------------------------------------------------------------------------
// Code generation: each SuperscalarHash program becomes one JS function over a 16-word state.
// ---------------------------------------------------------------------------------------------
import { HELPER_SRC, reciprocal } from './math64.mjs';

const rn = (r) => ({ l: `l${r}`, h: `h${r}` });

function genInstr(ins, k) {
  const d = rn(ins.dst), s = rn(ins.src);
  const t = `_${k}`;
  switch (ins.opcode) {
    case T.ISUB_R:
      return `{const x=(${d.l}>>>0)-(${s.l}>>>0);${d.h}=(${d.h}-${s.h}-(x<0?1:0))|0;${d.l}=x|0;}`;
    case T.IXOR_R: return `${d.l}^=${s.l};${d.h}^=${s.h};`;
    case T.IADD_RS: {
      const sh = (ins.mod >> 2) & 3;
      if (sh === 0) return `{const x=(${d.l}>>>0)+(${s.l}>>>0);${d.h}=(${d.h}+${s.h}+((x/4294967296)|0))|0;${d.l}=x|0;}`;
      return `{const sl=${s.l}<<${sh},sh=(${s.h}<<${sh})|(${s.l}>>>${32 - sh});const x=(${d.l}>>>0)+(sl>>>0);${d.h}=(${d.h}+sh+((x/4294967296)|0))|0;${d.l}=x|0;}`;
    }
    case T.IMUL_R:
      return `${d.l}=mulLo(${d.l},${d.h},${s.l},${s.h});${d.h}=HI;`;
    case T.IROR_C: {
      const c = ins.imm32 & 63;
      if (c === 32) return `{const x=${d.l};${d.l}=${d.h};${d.h}=x;}`;
      if (c < 32) return `{const x=(${d.l}>>>${c})|(${d.h}<<${32 - c});${d.h}=(${d.h}>>>${c})|(${d.l}<<${32 - c});${d.l}=x;}`;
      const c2 = c - 32;
      return `{const x=(${d.h}>>>${c2})|(${d.l}<<${32 - c2});${d.h}=(${d.l}>>>${c2})|(${d.h}<<${32 - c2});${d.l}=x;}`;
    }
    case T.IADD_C7: case T.IADD_C8: case T.IADD_C9: {
      const il = ins.imm32 | 0, ih = il < 0 ? -1 : 0;
      return `{const x=(${d.l}>>>0)+${il >>> 0};${d.h}=(${d.h}+${ih}+((x/4294967296)|0))|0;${d.l}=x|0;}`;
    }
    case T.IXOR_C7: case T.IXOR_C8: case T.IXOR_C9: {
      const il = ins.imm32 | 0, ih = il < 0 ? -1 : 0;
      return `${d.l}^=${il};${d.h}^=${ih};`;
    }
    case T.IMULH_R:
      return `{const bl=${s.l},bh=${s.h};${d.l}=mulhU(${d.l},${d.h},bl,bh);${d.h}=HI;}`;
    case T.ISMULH_R:
      return `{const bl=${s.l},bh=${s.h};${d.l}=mulhS(${d.l},${d.h},bl,bh);${d.h}=HI;}`;
    case T.IMUL_RCP: {
      const [rl, rh] = reciprocal(ins.imm32);
      return `${d.l}=mulLo(${d.l},${d.h},${rl},${rh});${d.h}=HI;`;
    }
    default: throw new Error('bad superscalar opcode ' + ins.opcode);
  }
}

/** Compile the 8 programs to JS. Returns {fns: [Function], addr: Int32Array(8)}; fn(state Int32Array(16)). */
export function compileSuperscalar(progs) {
  let src = HELPER_SRC;
  progs.forEach((p, i) => {
    let body = '';
    for (let r = 0; r < 8; r++) body += `let l${r}=s[${2 * r}],h${r}=s[${2 * r + 1}];\n`;
    p.instrs.forEach((ins, k) => { body += genInstr(ins, k) + '\n'; });
    for (let r = 0; r < 8; r++) body += `s[${2 * r}]=l${r};s[${2 * r + 1}]=h${r};\n`;
    src += `function p${i}(s){\n${body}}\n`;
  });
  src += `return [${progs.map((_, i) => 'p' + i).join(',')}];`;
  const fns = new Function(src)();
  return { fns, addr: Int32Array.from(progs.map((p) => p.addressReg)) };
}

const C_MUL = [0x4c957f2d | 0, 0x5851f42d | 0];
const ADDS = [
  9298411001130361340n, 12065312585734608966n, 9306329213124626780n, 5281919268842080866n,
  10536153434571861004n, 3398623926847679864n, 9549104520008361294n,
].map((x) => [Number(x & 0xffffffffn) | 0, Number(x >> 32n) | 0]);

import { umul, hiWord } from './math64.mjs';

/** Compute one 64-byte dataset item into out[outOff..outOff+16). cache: Int32Array view of the 256 MiB cache. */
export function initDatasetItem(cache, comp, item, out, outOff, s = new Int32Array(16)) {
  const lo = umul(item + 1, C_MUL[0]);
  const hi = (hiWord() + Math.imul(item + 1, C_MUL[1])) | 0;
  s[0] = lo; s[1] = hi;
  for (let i = 0; i < 7; i++) { s[2 * i + 2] = lo ^ ADDS[i][0]; s[2 * i + 3] = hi ^ ADDS[i][1]; }
  let rv = item;
  const fns = comp.fns, addr = comp.addr;
  for (let i = 0; i < 8; i++) {
    const mo = (rv & 4194303) << 4;
    fns[i](s);
    for (let q = 0; q < 16; q++) s[q] ^= cache[mo + q];
    rv = s[addr[i] * 2];
  }
  for (let q = 0; q < 16; q++) out[outOff + q] = s[q];
}
