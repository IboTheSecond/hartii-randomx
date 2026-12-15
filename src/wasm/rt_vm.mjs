// Hartii Labs RandomX - WebAssembly bytecode interpreter for one RandomX program (all 2048 iterations per call).
// Compiled once by V8 (TurboFan after warm-up): no per-program compile cost. Registers live in linear memory.
// Decoded entry (24 bytes): u32 op, u32 dst address, u32 src address (absolute), u32 mask/shift, i64 imm.
import { I32, I64, V128 } from './asm.mjs';
import { C_REGS, C_F, C_E, C_MISC, C_DEC, C_SS, C_MODE } from './layout.mjs';

const ld64 = (p, off = 0) => ['load', 'i64.load', p, off];
const st64 = (p, v, off = 0) => ['store', 'i64.store', p, v, off];
const ld32 = (p, off = 0) => ['load', 'i32.load', p, off];
const vconv = (addr, off = 0) => ['f64x2.convert_low_i32x4_s', ['vload64z', addr, off]];
const lo32 = (x) => ['i32.wrap_i64', x];
// scratchpad address for memory operands: spad + ((lo32(reg at sp) + imm32) & mask)
const memAddr = () => ['i32.add', 'spad', ['i32.and', ['i32.add', lo32(ld64('sp')), ld32('ip', 16)], ld32('ip', 12)]];
const MASK_LANE = 0x00ffffffffffffffn;

// ---- floating point: nearest rounding inline; directed rounding as branch-free SIMD (same flops as the scalar port) ----
const Z = ['v128c', 0n, 0n];
const BIGV = ['f64x2.splat', ['f64', 8.0e298]];
const SPLITV = ['f64x2.splat', ['f64', 134217729]];
const vfin = (x) => ['f64x2.eq', ['f64x2.sub', x, x], Z];
const nzv = (x) => ['f64x2.ne', x, Z];
// error of the product p = x*y (Dekker), result in 'verr'
function twoProdErr(x, y, p) {
  return [
    ['set', 'vc', ['f64x2.mul', SPLITV, x]], ['set', 'vah', ['f64x2.sub', 'vc', ['f64x2.sub', 'vc', x]]], ['set', 'val', ['f64x2.sub', x, 'vah']],
    ['set', 'vc', ['f64x2.mul', SPLITV, y]], ['set', 'vbh', ['f64x2.sub', 'vc', ['f64x2.sub', 'vc', y]]], ['set', 'vbl', ['f64x2.sub', y, 'vbh']],
    ['set', 'verr', ['f64x2.add', ['f64x2.add', ['f64x2.add', ['f64x2.sub', ['f64x2.mul', 'vah', 'vbh'], p], ['f64x2.mul', 'vah', 'vbl']], ['f64x2.mul', 'val', 'vbh']], ['f64x2.mul', 'val', 'vbl']]],
  ];
}
// vres = s stepped by one ulp where the exact result lies on the wrong side of s (mode constants in cnA..D2)
function adjust() {
  return [
    ['set', 'vsp', ['f64x2.gt', 'vs', Z]], ['set', 'ven', ['f64x2.lt', 'verr', Z]], ['set', 'vep', ['f64x2.gt', 'verr', Z]],
    ['set', 'vcond', ['v128.or',
      ['v128.and', 'ven', ['v128.or', 'cnA', ['v128.and', 'cnB', 'vsp']]],
      ['v128.and', 'vep', ['v128.or', 'cpA', ['v128.andnot', 'cpB', 'vsp']]]]],
    ['set', 'vres', ['i64x2.add', 'vs', ['v128.and', ['v128.bitselect', 'D1', 'D2', 'vsp'], 'vcond']]],
  ];
}
// va = dest register value, vb = operand; kind: add sub mul div
function fpDirected(kind) {
  const guarded = (okExpr, fast) => [
    ['set', 'vok', okExpr],
    ['if', ['i64x2.all_true', 'vok'], [...fast, ...adjust()], [['set', 'vres', ['call', { add: 'vaddR', sub: 'vsubR', mul: 'vmulR', div: 'vdivR' }[kind], 'va', 'vb', 'fprc']]]],
  ];
  if (kind === 'add' || kind === 'sub') {
    const b = kind === 'sub' ? 'vnb' : 'vb';
    return [
      ...(kind === 'sub' ? [['set', 'vnb', ['f64x2.neg', 'vb']]] : []),
      ['set', 'vs', ['f64x2.add', 'va', b]],
      ...guarded(vfin('vs'), [
        ['set', 'vbbv', ['f64x2.sub', 'vs', 'va']],
        ['set', 'verr', ['f64x2.add', ['f64x2.sub', 'va', ['f64x2.sub', 'vs', 'vbbv']], ['f64x2.sub', b, 'vbbv']]],
      ]),
    ];
  }
  if (kind === 'mul') {
    return [
      ['set', 'vs', ['f64x2.mul', 'va', 'vb']],
      ...guarded(['v128.and', ['v128.and', ['f64x2.lt', ['f64x2.abs', 'va'], BIGV], ['f64x2.lt', ['f64x2.abs', 'vb'], BIGV]], ['v128.and', vfin('vs'), nzv('vs')]], twoProdErr('va', 'vb', 'vs')),
    ];
  }
  return [ // div
    ['set', 'vs', ['f64x2.div', 'va', 'vb']],
    ...guarded(['v128.and', ['v128.and', vfin('vs'), nzv('vs')], ['f64x2.le', ['f64x2.abs', 'vs'], BIGV]], [
      ['set', 'vp', ['f64x2.mul', 'vs', 'vb']],
      ...twoProdErr('vs', 'vb', 'vp'),
      ['set', 'vrem', ['f64x2.sub', ['f64x2.sub', 'va', 'vp'], 'verr']],
      ['set', 'verr', ['v128.bitselect', ['f64x2.neg', 'vrem'], 'vrem', ['f64x2.lt', 'vb', Z]]],
    ]),
  ];
}
const NEAREST = { add: 'f64x2.add', sub: 'f64x2.sub', mul: 'f64x2.mul', div: 'f64x2.div' };
function fbin(kind) { // dest f/e register at dp, operand register at sp
  return [['set', 'va', ['vload', 'dp']], ['set', 'vb', ['vload', 'sp']],
    ['if', ['i32.eqz', 'fprc'], [['vstore', 'dp', [NEAREST[kind], 'va', 'vb']]], [...fpDirected(kind), ['vstore', 'dp', 'vres']]]];
}
function fbinM(kind, masked) { // operand loaded from the scratchpad
  const operand = masked ? ['v128.or', ['v128.and', vconv(memAddr()), 'eAnd'], 'eOr'] : vconv(memAddr());
  return [['set', 'va', ['vload', 'dp']], ['set', 'vb', operand],
    ['if', ['i32.eqz', 'fprc'], [['vstore', 'dp', [NEAREST[kind], 'va', 'vb']]], [...fpDirected(kind), ['vstore', 'dp', 'vres']]]];
}
function fsqrt() {
  return [['set', 'va', ['vload', 'dp']],
    ['if', ['i32.eqz', 'fprc'], [['vstore', 'dp', ['f64x2.sqrt', 'va']]], [
      ['set', 'vok', ['v128.and', ['f64x2.gt', 'va', Z], ['f64x2.le', 'va', BIGV]]],
      ['if', ['i64x2.all_true', 'vok'], [
        ['set', 'vs', ['f64x2.sqrt', 'va']], ['set', 'vp', ['f64x2.mul', 'vs', 'vs']],
        ...twoProdErr('vs', 'vs', 'vp'),
        ['set', 'verr', ['f64x2.sub', ['f64x2.sub', 'va', 'vp'], 'verr']],
        ...adjust(),
      ], [['set', 'vres', ['call', 'vsqrtR', 'va', 'fprc']]]],
      ['vstore', 'dp', 'vres'],
    ]]];
}
// load the six per-mode constant vectors (written by modeConsts) into locals
const loadModeConsts = () => ['cnA', 'cnB', 'cpA', 'cpB', 'D1', 'D2'].map((n, k) => ['set', n, ['vload', 'ctx', C_MODE + 16 * k]]);

const HANDLERS = {
  0: [st64('dp', ['i64.add', ['i64.add', ld64('dp'), ['i64.shl', ld64('sp'), ['i64.extend_i32_u', ld32('ip', 12)]]], ld64('ip', 16)])], // IADD_RS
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
  18: fbin('add'),
  19: fbinM('add', false),
  20: fbin('sub'),
  21: fbinM('sub', false),
  22: [['vstore', 'dp', ['v128.xor', ['vload', 'dp'], ['v128c', 0x80f0000000000000n, 0x80f0000000000000n]]]],
  23: fbin('mul'),
  24: fbinM('div', true),
  25: fsqrt(),
  26: [ // CBRANCH
    ['set', 't0', ['i64.add', ld64('dp'), ld64('ip', 16)]], st64('dp', 't0'),
    ['if', ['i32.eqz', ['i32.and', lo32('t0'), ld32('ip', 12)]], [
      ['set', 'ip', ld32('ip', 8)],
      ['br', 'next'],
    ]],
  ],
  27: [['set', 'fprc', ['i32.and', lo32(['i64.rotr', ld64('sp'), ld64('ip', 16)]), 3]], ['call', 'modeConsts', ['i32.add', 'ctx', C_MODE], 'fprc'], ...loadModeConsts()], // CFROUND
  28: [st64(['i32.add', 'spad', ['i32.and', ['i32.add', lo32(ld64('dp')), ld32('ip', 16)], ld32('ip', 12)]], ld64('sp'))], // ISTORE
  29: [], // NOP
  30: [['br', 'iterdone']], // END sentinel
};

function dispatch() {
  // nested blocks h30 .. h0 with the br_table innermost; handler k code follows block hk's end
  let nodes = [['br_table', 'op', Array.from({ length: 31 }, (_, k) => 'h' + k), 'h29']];
  for (let k = 0; k <= 30; k++) {
    const code = HANDLERS[k] || [];
    nodes = [['block', 'h' + k, nodes], ...code, ...(k === 30 ? [] : [['set', 'ip', ['i32.add', 'ip', 24]], ['br', 'next']])];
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

const ONES = ['v128c', -1n, -1n], ONE = ['v128c', 1n, 1n];
// per-mode constants for the branch-free adjust step: cond = en&(cnA|cnB&sp) | ep&(cpA|cpB&~sp); delta = sp ? D1 : D2
function modeConstsDef() {
  const row = (m) => {
    const [cnA, cnB, cpA, cpB, D1, D2] = m;
    return [cnA, cnB, cpA, cpB, D1, D2].map((v, k) => ['vstore', 'p', v, 16 * k]);
  };
  const T = [ // mode 1 (down), mode 2 (up), mode 3 (toward zero); mode 0 never uses them
    [ONES, Z, Z, Z, ['v128c', -1n, -1n], ONE],
    [Z, Z, ONES, Z, ONE, ['v128c', -1n, -1n]],
    [Z, ONES, Z, ONES, ['v128c', -1n, -1n], ['v128c', -1n, -1n]],
  ];
  return {
    name: 'modeConsts', params: [['p', I32], ['mode', I32]], locals: [], body: [
      ['if', ['i32.eq', 'mode', 1], row(T[0]), [['if', ['i32.eq', 'mode', 2], row(T[1]), [['if', ['i32.eq', 'mode', 3], row(T[2]), row([Z, Z, Z, Z, Z, Z])]]]]],
    ],
  };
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
      ['set', 'op', ld32('ip')],
      ['set', 'dp', ld32('ip', 4)],
      ['set', 'sp', ld32('ip', 8)],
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
      ['t0', I64], ['v0', V128], ['eAnd', V128], ['eOr', V128],
      ...['va', 'vb', 'vnb', 'vs', 'vok', 'vbbv', 'verr', 'vsp', 'ven', 'vep', 'vcond', 'vres', 'vc', 'vah', 'val', 'vbh', 'vbl', 'vp', 'vrem', 'cnA', 'cnB', 'cpA', 'cpB', 'D1', 'D2'].map((n) => [n, V128])],
    body: [
      ['set', 'fprc', ld32('ctx', C_MISC)], ['set', 'ma', ld32('ctx', C_MISC + 4)], ['set', 'mx', ld32('ctx', C_MISC + 8)], ['set', 'doff', ld32('ctx', C_MISC + 12)],
      ['set', 'rr0', ld32('ctx', C_MISC + 32)], ['set', 'rr1', ld32('ctx', C_MISC + 36)], ['set', 'rr2', ld32('ctx', C_MISC + 40)], ['set', 'rr3', ld32('ctx', C_MISC + 44)],
      ['set', 'spA0', 'mx'], ['set', 'spA1', 'ma'],
      ['set', 'ctxDec', ['i32.add', 'ctx', C_DEC]],
      ['set', 'eOr', ['vload', 'ctx', C_MISC + 16]],
      ['set', 'eAnd', ['v128c', MASK_LANE, MASK_LANE]],
      ...[0, 1, 2, 3].map((k) => ['vstore', 'ctx', ['v128c', 0n, 0n], C_REGS + 16 * k]),
      ['set', 'ic', 0],
      ['call', 'modeConsts', ['i32.add', 'ctx', C_MODE], 'fprc'], ...loadModeConsts(),
      ['loop', 'iter', iterBody],
      ['store', 'i32.store', 'ctx', 'fprc', C_MISC],
    ],
  };
  return [mulhuDef('mulhu', false), mulhuDef('mulhs', true), modeConstsDef(), exec];
}
