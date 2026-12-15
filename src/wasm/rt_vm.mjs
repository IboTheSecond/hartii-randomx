// Hartii Labs RandomX - WebAssembly bytecode interpreter for one RandomX program (all 2048 iterations per call).
// Compiled once by V8 (TurboFan after warm-up): no per-program compile cost. Registers live in linear memory.
// Decoded entry (16 bytes): u8 op, u8 dst, u16 src (byte offsets from ctx), u32 mask/shift, i64 imm.
import { I32, I64, V128 } from './asm.mjs';
import { C_REGS, C_F, C_E, C_MISC, C_DEC, C_SS } from './layout.mjs';

const ld64 = (p, off = 0) => ['load', 'i64.load', p, off];
const st64 = (p, v, off = 0) => ['store', 'i64.store', p, v, off];
const ld32 = (p, off = 0) => ['load', 'i32.load', p, off];
const vconv = (addr, off = 0) => ['f64x2.convert_low_i32x4_s', ['vload64z', addr, off]];
const lo32 = (x) => ['i32.wrap_i64', x];
// scratchpad address for memory operands: spad + ((lo32(reg at sp) + imm32) & mask)
const memAddr = () => ['i32.add', 'spad', ['i32.and', ['i32.add', lo32(ld64('sp')), ld32('ip', 8)], ld32('ip', 4)]];
const MASK_LANE = 0x00ffffffffffffffn;

function fbin(nearest, helper) {
  return [['vstore', 'dp', ['ifv', V128, ['i32.eqz', 'fprc'],
    [[nearest, ['vload', 'dp'], ['vload', 'sp']]],
    [['call', helper, ['vload', 'dp'], ['vload', 'sp'], 'fprc']]]]];
}
function fbinM(nearest, helper, masked) {
  const operand = masked ? ['v128.or', ['v128.and', vconv(memAddr()), 'eAnd'], 'eOr'] : vconv(memAddr());
  return [['set', 'v0', operand], ['vstore', 'dp', ['ifv', V128, ['i32.eqz', 'fprc'],
    [[nearest, ['vload', 'dp'], 'v0']],
    [['call', helper, ['vload', 'dp'], 'v0', 'fprc']]]]];
}

const HANDLERS = {
  0: [st64('dp', ['i64.add', ['i64.add', ld64('dp'), ['i64.shl', ld64('sp'), ['i64.extend_i32_u', ld32('ip', 4)]]], ld64('ip', 8)])], // IADD_RS
  1: [st64('dp', ['i64.add', ld64('dp'), ld64(memAddr())])],
  2: [st64('dp', ['i64.sub', ld64('dp'), ld64('sp')])],
  3: [st64('dp', ['i64.sub', ld64('dp'), ld64(memAddr())])],
  4: [st64('dp', ['i64.mul', ld64('dp'), ld64('sp')])],
  5: [st64('dp', ['i64.mul', ld64('dp'), ld64(memAddr())])],
  6: [st64('dp', ['call', 'mulhu', ld64('dp'), ld64('sp')])],
  7: [st64('dp', ['call', 'mulhu', ld64('dp'), ld64(memAddr())])],
  8: [st64('dp', ['call', 'mulhs', ld64('dp'), ld64('sp')])],
  9: [st64('dp', ['call', 'mulhs', ld64('dp'), ld64(memAddr())])],
  11: [st64('dp', ['i64.sub', 0n, ld64('dp')])],
  12: [st64('dp', ['i64.xor', ld64('dp'), ld64('sp')])],
  13: [st64('dp', ['i64.xor', ld64('dp'), ld64(memAddr())])],
  14: [st64('dp', ['i64.rotr', ld64('dp'), ld64('sp')])],
  15: [st64('dp', ['i64.rotl', ld64('dp'), ld64('sp')])],
  16: [['set', 't0', ld64('dp')], st64('dp', ld64('sp')), st64('sp', 't0')],
  17: [['vstore', 'dp', ['shuf', ['vload', 'dp'], ['vload', 'dp'], [8, 9, 10, 11, 12, 13, 14, 15, 0, 1, 2, 3, 4, 5, 6, 7]]]],
  18: fbin('f64x2.add', 'vaddR'),
  19: fbinM('f64x2.add', 'vaddR', false),
  20: fbin('f64x2.sub', 'vsubR'),
  21: fbinM('f64x2.sub', 'vsubR', false),
  22: [['vstore', 'dp', ['v128.xor', ['vload', 'dp'], ['v128c', 0x80f0000000000000n, 0x80f0000000000000n]]]],
  23: fbin('f64x2.mul', 'vmulR'),
  24: fbinM('f64x2.div', 'vdivR', true),
  25: [['vstore', 'dp', ['ifv', V128, ['i32.eqz', 'fprc'], [['f64x2.sqrt', ['vload', 'dp']]], [['call', 'vsqrtR', ['vload', 'dp'], 'fprc']]]]],
  26: [ // CBRANCH
    ['set', 't0', ['i64.add', ld64('dp'), ld64('ip', 8)]], st64('dp', 't0'),
    ['if', ['i32.eqz', ['i32.and', lo32('t0'), ld32('ip', 4)]], [
      ['set', 'ip', ['i32.add', 'ctxDec', ['i32.shl', ['load', 'i32.load16_u', 'ip', 2], 4]]],
      ['br', 'next'],
    ]],
  ],
  27: [['set', 'fprc', ['i32.and', lo32(['i64.rotr', ld64('sp'), ld64('ip', 8)]), 3]]], // CFROUND
  28: [st64(['i32.add', 'spad', ['i32.and', ['i32.add', lo32(ld64('dp')), ld32('ip', 8)], ld32('ip', 4)]], ld64('sp'))], // ISTORE
  29: [], // NOP
  30: [['br', 'iterdone']], // END sentinel
};

function dispatch() {
  // nested blocks h30 .. h0 with the br_table innermost; handler k code follows block hk's end
  let nodes = [['br_table', 'op', Array.from({ length: 31 }, (_, k) => 'h' + k), 'h29']];
  for (let k = 0; k <= 30; k++) {
    const code = HANDLERS[k] || [];
    nodes = [['block', 'h' + k, nodes], ...code, ...(k === 30 ? [] : [['set', 'ip', ['i32.add', 'ip', 16]], ['br', 'next']])];
  }
  return nodes;
}

function mulhuDef(name, signed) {
  const body = [
    ['set', 'll', ['i64.mul', ['i64.and', 'x', 0xffffffffn], ['i64.and', 'y', 0xffffffffn]]],
    ['set', 'lh', ['i64.mul', ['i64.and', 'x', 0xffffffffn], ['i64.shr_u', 'y', 32n]]],
    ['set', 'hl', ['i64.mul', ['i64.shr_u', 'x', 32n], ['i64.and', 'y', 0xffffffffn]]],
    ['set', 'lh', ['i64.add', 'lh', ['i64.shr_u', 'll', 32n]]],
    ['set', 'hl', ['i64.add', 'hl', ['i64.and', 'lh', 0xffffffffn]]],
    ['set', 'hh', ['i64.add', ['i64.add', ['i64.mul', ['i64.shr_u', 'x', 32n], ['i64.shr_u', 'y', 32n]], ['i64.shr_u', 'lh', 32n]], ['i64.shr_u', 'hl', 32n]]],
  ];
  if (signed) body.push(['return', ['i64.sub', ['i64.sub', 'hh', ['i64.and', ['i64.shr_s', 'x', 63n], 'y']], ['i64.and', ['i64.shr_s', 'y', 63n], 'x']]]);
  else body.push(['return', 'hh']);
  return { name, params: [['x', I64], ['y', I64]], locals: [['ll', I64], ['lh', I64], ['hl', I64], ['hh', I64]], results: [I64], body };
}

export function vmDefs() {
  const iterBody = [
    // x = r[rr0] ^ r[rr1]; spAddr update
    ['set', 't0', ['i64.xor', ld64(['i32.add', 'ctx', 'rr0']), ld64(['i32.add', 'ctx', 'rr1'])]],
    ['set', 'spA0', ['i32.and', ['i32.xor', 'spA0', lo32('t0')], 0x1fffc0]],
    ['set', 'spA1', ['i32.and', ['i32.xor', 'spA1', lo32(['i64.shr_u', 't0', 32n])], 0x1fffc0]],
    ['set', 'ta', ['i32.add', 'spad', 'spA0']],
    ...[0, 1, 2, 3].map((k) => ['vstore', 'ctx', ['v128.xor', ['vload', 'ctx', C_REGS + 16 * k], ['vload', 'ta', 16 * k]], C_REGS + 16 * k]),
    ['set', 'ta', ['i32.add', 'spad', 'spA1']],
    ...[0, 1, 2, 3].map((k) => ['vstore', 'ctx', vconv('ta', 8 * k), C_F + 16 * k]),
    ...[0, 1, 2, 3].map((k) => ['vstore', 'ctx', ['v128.or', ['v128.and', vconv('ta', 32 + 8 * k), 'eAnd'], 'eOr'], C_E + 16 * k]),
    ['set', 'ip', 'ctxDec'],
    ['block', 'iterdone', [['loop', 'next', [
      ['set', 'op', ['load', 'i32.load8_u', 'ip']],
      ['set', 'dp', ['i32.add', 'ctx', ['load', 'i32.load8_u', 'ip', 1]]],
      ['set', 'sp', ['i32.add', 'ctx', ['load', 'i32.load16_u', 'ip', 2]]],
      ...dispatch(),
    ]]]],
    // end of iteration
    ['set', 'mx', ['i32.and', ['i32.xor', ['i32.xor', 'mx', lo32(ld64(['i32.add', 'ctx', 'rr2']))], lo32(ld64(['i32.add', 'ctx', 'rr3']))], 0x7fffffc0]],
    ['set', 'ta', ['i32.add', 'doff', 'ma']],
    ['if', ['i32.eqz', 'dsb'], [
      ['call', 'ssItem', ['i32.shr_u', 'ta', 6], ['i32.add', 'ctx', C_SS]],
      ['set', 'ta', ['i32.add', 'ctx', C_SS]],
    ], [
      ['set', 'ta', ['i32.add', 'dsb', 'ta']],
    ]],
    ...[0, 1, 2, 3].map((k) => ['vstore', 'ctx', ['v128.xor', ['vload', 'ctx', C_REGS + 16 * k], ['vload', 'ta', 16 * k]], C_REGS + 16 * k]),
    ['set', 'ta', 'ma'], ['set', 'ma', 'mx'], ['set', 'mx', 'ta'],
    ['set', 'ta', ['i32.add', 'spad', 'spA1']],
    ...[0, 1, 2, 3].map((k) => ['vstore', 'ta', ['vload', 'ctx', C_REGS + 16 * k], 16 * k]),
    ['set', 'tb', ['i32.add', 'spad', 'spA0']],
    ...[0, 1, 2, 3].map((k) => ['vstore', 'ctx', ['v128.xor', ['vload', 'ctx', C_F + 16 * k], ['vload', 'ctx', C_E + 16 * k]], C_F + 16 * k]),
    ...[0, 1, 2, 3].map((k) => ['vstore', 'tb', ['vload', 'ctx', C_F + 16 * k], 16 * k]),
    ['set', 'spA0', 0], ['set', 'spA1', 0],
    ['set', 'ic', ['i32.add', 'ic', 1]],
    ['br_if', 'iter', ['i32.lt_u', 'ic', 'iters']],
  ];
  const exec = {
    name: 'execProgram', export: true, params: [['ctx', I32], ['spad', I32], ['dsb', I32], ['iters', I32]],
    locals: [['ip', I32], ['op', I32], ['dp', I32], ['sp', I32], ['ma', I32], ['mx', I32], ['spA0', I32], ['spA1', I32], ['ic', I32], ['fprc', I32],
      ['doff', I32], ['ta', I32], ['tb', I32], ['rr0', I32], ['rr1', I32], ['rr2', I32], ['rr3', I32], ['ctxDec', I32],
      ['t0', I64], ['v0', V128], ['eAnd', V128], ['eOr', V128]],
    body: [
      ['set', 'fprc', ld32('ctx', C_MISC)], ['set', 'ma', ld32('ctx', C_MISC + 4)], ['set', 'mx', ld32('ctx', C_MISC + 8)], ['set', 'doff', ld32('ctx', C_MISC + 12)],
      ['set', 'rr0', ld32('ctx', C_MISC + 32)], ['set', 'rr1', ld32('ctx', C_MISC + 36)], ['set', 'rr2', ld32('ctx', C_MISC + 40)], ['set', 'rr3', ld32('ctx', C_MISC + 44)],
      ['set', 'spA0', 'mx'], ['set', 'spA1', 'ma'],
      ['set', 'ctxDec', ['i32.add', 'ctx', C_DEC]],
      ['set', 'eOr', ['vload', 'ctx', C_MISC + 16]],
      ['set', 'eAnd', ['v128c', MASK_LANE, MASK_LANE]],
      ...[0, 1, 2, 3].map((k) => ['vstore', 'ctx', ['v128c', 0n, 0n], C_REGS + 16 * k]),
      ['set', 'ic', 0],
      ['loop', 'iter', iterBody],
      ['store', 'i32.store', 'ctx', 'fprc', C_MISC],
    ],
  };
  return [mulhuDef('mulhu', false), mulhuDef('mulhs', true), exec];
}
