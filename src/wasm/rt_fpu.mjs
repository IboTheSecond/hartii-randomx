// Hartii Labs RandomX - WebAssembly runtime part 2: directed-rounding float helpers (port of src/engine/fpu.mjs).
// Modes: 0 nearest, 1 down, 2 up, 3 toward zero. v128 wrappers apply the scalar routine to both lanes.
import { F64, I32, I64, V128 } from './asm.mjs';

const MAX = 1.7976931348623157e308, BIG = 8.0e298, SD = 7.888609052210118e-31, SU = 1.2676506002282294e30, SPLIT = 134217729;
const finite = (x) => ['f64.eq', ['f64.sub', x, x], ['f64', 0]]; // x - x === 0

const nextUp = {
  name: 'nextUp', params: [['x', F64]], locals: [['b', I64]], results: [F64], body: [
    ['set', 'b', ['i64.reinterpret_f64', 'x']],
    ['if', ['f64.gt', 'x', ['f64', 0]], [['return', ['f64.reinterpret_i64', ['i64.add', 'b', 1n]]]]],
    ['if', ['f64.lt', 'x', ['f64', 0]], [['return', ['f64.reinterpret_i64', ['i64.sub', 'b', 1n]]]]],
    ['return', ['f64.reinterpret_i64', 1n]],
  ],
};
const nextDown = {
  name: 'nextDown', params: [['x', F64]], locals: [['b', I64]], results: [F64], body: [
    ['set', 'b', ['i64.reinterpret_f64', 'x']],
    ['if', ['f64.gt', 'x', ['f64', 0]], [['return', ['f64.reinterpret_i64', ['i64.sub', 'b', 1n]]]]],
    ['if', ['f64.lt', 'x', ['f64', 0]], [['return', ['f64.reinterpret_i64', ['i64.add', 'b', 1n]]]]],
    ['return', ['f64.reinterpret_i64', 0x8000000000000001n]],
  ],
};
const adjust = {
  name: 'adjust', params: [['r', F64], ['err', F64], ['mode', I32]], locals: [], results: [F64], body: [
    ['if', ['i32.or', ['f64.eq', 'err', ['f64', 0]], ['i32.eqz', 'mode']], [['return', 'r']]],
    ['if', ['i32.eq', 'mode', 1], [['return', ['ifv', F64, ['f64.lt', 'err', ['f64', 0]], [['call', 'nextDown', 'r']], ['r']]]]],
    ['if', ['i32.eq', 'mode', 2], [['return', ['ifv', F64, ['f64.gt', 'err', ['f64', 0]], [['call', 'nextUp', 'r']], ['r']]]]],
    ['if', ['f64.gt', 'r', ['f64', 0]], [['return', ['ifv', F64, ['f64.lt', 'err', ['f64', 0]], [['call', 'nextDown', 'r']], ['r']]]]],
    ['if', ['f64.lt', 'r', ['f64', 0]], [['return', ['ifv', F64, ['f64.gt', 'err', ['f64', 0]], [['call', 'nextUp', 'r']], ['r']]]]],
    ['return', 'r'],
  ],
};
const overflow = {
  name: 'overflow', params: [['r', F64], ['mode', I32]], locals: [], results: [F64], body: [
    ['if', ['f64.gt', 'r', ['f64', 0]], [['return', ['ifv', F64, ['i32.or', ['i32.eq', 'mode', 1], ['i32.eq', 'mode', 3]], [['f64', MAX]], ['r']]]]],
    ['return', ['ifv', F64, ['i32.or', ['i32.eq', 'mode', 2], ['i32.eq', 'mode', 3]], [['f64', -MAX]], ['r']]],
  ],
};
const twoProdErr = {
  name: 'twoProdErr', params: [['a', F64], ['b', F64], ['p', F64]], locals: [['c', F64], ['ah', F64], ['al', F64], ['bh', F64], ['bl', F64]], results: [F64], body: [
    ['set', 'c', ['f64.mul', ['f64', SPLIT], 'a']], ['set', 'ah', ['f64.sub', 'c', ['f64.sub', 'c', 'a']]], ['set', 'al', ['f64.sub', 'a', 'ah']],
    ['set', 'c', ['f64.mul', ['f64', SPLIT], 'b']], ['set', 'bh', ['f64.sub', 'c', ['f64.sub', 'c', 'b']]], ['set', 'bl', ['f64.sub', 'b', 'bh']],
    ['return', ['f64.add', ['f64.add', ['f64.add', ['f64.sub', ['f64.mul', 'ah', 'bh'], 'p'], ['f64.mul', 'ah', 'bl']], ['f64.mul', 'al', 'bh']], ['f64.mul', 'al', 'bl']]],
  ],
};
const addR = {
  name: 'addR', params: [['a', F64], ['b', F64], ['mode', I32]], locals: [['s', F64], ['bb', F64]], results: [F64], body: [
    ['set', 's', ['f64.add', 'a', 'b']],
    ['if', ['i32.eqz', finite('s')], [
      ['if', ['i32.and', ['f64.eq', 's', 's'], ['i32.and', finite('a'), finite('b')]], [['return', ['call', 'overflow', 's', 'mode']]]],
      ['return', 's'],
    ]],
    ['set', 'bb', ['f64.sub', 's', 'a']],
    ['return', ['call', 'adjust', 's', ['f64.add', ['f64.sub', 'a', ['f64.sub', 's', 'bb']], ['f64.sub', 'b', 'bb']], 'mode']],
  ],
};
const mulR = {
  name: 'mulR', params: [['a', F64], ['b', F64], ['mode', I32]], locals: [['p', F64], ['aa', F64], ['ab', F64], ['x', F64], ['y', F64], ['q', F64], ['err', F64], ['r', F64]], results: [F64], body: [
    ['set', 'p', ['f64.mul', 'a', 'b']],
    ['set', 'aa', ['f64.abs', 'a']], ['set', 'ab', ['f64.abs', 'b']],
    ['if', ['i32.and', ['f64.lt', 'aa', ['f64', BIG]], ['i32.and', ['f64.lt', 'ab', ['f64', BIG]], finite('p')]],
      [['return', ['call', 'adjust', 'p', ['call', 'twoProdErr', 'a', 'b', 'p'], 'mode']]]],
    ['if', ['i32.or', ['f64.ne', 'p', 'p'], ['i32.or', ['i32.eqz', finite('a')], ['i32.eqz', finite('b')]]], [['return', 'p']]],
    ['set', 'x', 'a'], ['set', 'y', 'b'],
    ['if', ['f64.ge', 'aa', 'ab'], [['set', 'x', ['f64.mul', 'a', ['f64', SD]]]], [['set', 'y', ['f64.mul', 'b', ['f64', SD]]]]],
    ['set', 'q', ['f64.mul', 'x', 'y']],
    ['set', 'err', ['call', 'twoProdErr', 'x', 'y', 'q']],
    ['set', 'r', ['f64.mul', 'q', ['f64', SU]]],
    ['if', ['i32.eqz', finite('r')], [['return', ['call', 'overflow', 'r', 'mode']]]],
    ['return', ['call', 'adjust', 'r', 'err', 'mode']],
  ],
};
const divR = {
  name: 'divR', params: [['a', F64], ['b', F64], ['mode', I32]], locals: [['q', F64], ['aa', F64], ['qq', F64], ['p', F64], ['rem', F64], ['err', F64]], results: [F64], body: [
    ['set', 'q', ['f64.div', 'a', 'b']],
    ['if', ['i32.or', ['i32.eqz', finite('q')], ['i32.or', ['i32.eqz', finite('a')], ['i32.or', ['i32.eqz', finite('b')], ['f64.eq', 'b', ['f64', 0]]]]], [
      ['if', ['i32.and', ['f64.eq', 'q', 'q'], ['i32.and', finite('a'), ['i32.and', finite('b'), ['f64.ne', 'b', ['f64', 0]]]]], [['return', ['call', 'overflow', 'q', 'mode']]]],
      ['return', 'q'],
    ]],
    ['set', 'aa', 'a'], ['set', 'qq', 'q'],
    ['if', ['f64.gt', ['f64.abs', 'q'], ['f64', BIG]], [['set', 'aa', ['f64.mul', 'a', ['f64', SD]]], ['set', 'qq', ['f64.mul', 'q', ['f64', SD]]]]],
    ['set', 'p', ['f64.mul', 'qq', 'b']],
    ['set', 'rem', ['f64.sub', ['f64.sub', 'aa', 'p'], ['call', 'twoProdErr', 'qq', 'b', 'p']]],
    ['set', 'err', ['ifv', F64, ['f64.lt', 'b', ['f64', 0]], [['f64.neg', 'rem']], ['rem']]],
    ['return', ['call', 'adjust', 'q', 'err', 'mode']],
  ],
};
const sqrtR = {
  name: 'sqrtR', params: [['a', F64], ['mode', I32]], locals: [['s', F64], ['a2', F64], ['s2', F64], ['p2', F64], ['p', F64]], results: [F64], body: [
    ['set', 's', ['f64.sqrt', 'a']],
    ['if', ['f64.gt', 'a', ['f64', BIG]], [
      ['set', 'a2', ['f64.mul', 'a', ['f64', 6.223015277861142e-61]]],
      ['set', 's2', ['f64.sqrt', 'a2']],
      ['set', 'p2', ['f64.mul', 's2', 's2']],
      ['return', ['call', 'adjust', 's', ['f64.sub', ['f64.sub', 'a2', 'p2'], ['call', 'twoProdErr', 's2', 's2', 'p2']], 'mode']],
    ]],
    ['set', 'p', ['f64.mul', 's', 's']],
    ['return', ['call', 'adjust', 's', ['f64.sub', ['f64.sub', 'a', 'p'], ['call', 'twoProdErr', 's', 's', 'p']], 'mode']],
  ],
};
const lanes = (fn) => ['f64x2.replace_lane'];
const wrap2 = (name, scalar, neg) => ({
  name, params: [['a', V128], ['b', V128], ['mode', I32]], locals: [], results: [V128], body: [
    ['return', ['rlane', 'f64x2.replace_lane',
      ['rlane', 'f64x2.replace_lane', ['v128c', 0, 0],
        ['call', scalar, ['lane', 'f64x2.extract_lane', 'a', 0], neg ? ['f64.neg', ['lane', 'f64x2.extract_lane', 'b', 0]] : ['lane', 'f64x2.extract_lane', 'b', 0], 'mode'], 0],
      ['call', scalar, ['lane', 'f64x2.extract_lane', 'a', 1], neg ? ['f64.neg', ['lane', 'f64x2.extract_lane', 'b', 1]] : ['lane', 'f64x2.extract_lane', 'b', 1], 'mode'], 1]],
  ],
});
const vsqrt = {
  name: 'vsqrtS', params: [['a', V128], ['mode', I32]], locals: [], results: [V128], body: [
    ['return', ['rlane', 'f64x2.replace_lane',
      ['rlane', 'f64x2.replace_lane', ['v128c', 0, 0], ['call', 'sqrtR', ['lane', 'f64x2.extract_lane', 'a', 0], 'mode'], 0],
      ['call', 'sqrtR', ['lane', 'f64x2.extract_lane', 'a', 1], 'mode'], 1]],
  ],
};

export function fpuDefs() {
  const scalars = [nextUp, nextDown, adjust, overflow, twoProdErr, addR, mulR, divR, sqrtR];
  // scalar entry points are also exported for tests
  for (const s of [addR, mulR, divR, sqrtR]) s.export = true;
  return [...scalars, wrap2('vaddS', 'addR', false), wrap2('vsubS', 'addR', true), wrap2('vmulS', 'mulR', false), wrap2('vdivS', 'divR', false), vsqrt, ...simdDefs()];
}

// ---- SIMD fast paths (both lanes at once). Same flops in the same order as the scalar port, so results are bit-identical;
// any lane outside the safe range (non-finite, zero result, huge operands) sends the whole call to the scalar fallback.
const splat = (x) => ['f64x2.splat', ['f64', x]];
const ONES = ['v128c', -1n, -1n], ONE = ['v128c', 1n, 1n], ZEROV = ['v128c', 0n, 0n];
const vfinite = (x) => ['f64x2.eq', ['f64x2.sub', x, x], ZEROV];
const vTwoProdErr = {
  name: 'vTwoProdErr', params: [['a', V128], ['b', V128], ['p', V128]], locals: [['c', V128], ['ah', V128], ['al', V128], ['bh', V128], ['bl', V128]], results: [V128], body: [
    ['set', 'c', ['f64x2.mul', splat(SPLIT), 'a']], ['set', 'ah', ['f64x2.sub', 'c', ['f64x2.sub', 'c', 'a']]], ['set', 'al', ['f64x2.sub', 'a', 'ah']],
    ['set', 'c', ['f64x2.mul', splat(SPLIT), 'b']], ['set', 'bh', ['f64x2.sub', 'c', ['f64x2.sub', 'c', 'b']]], ['set', 'bl', ['f64x2.sub', 'b', 'bh']],
    ['return', ['f64x2.add', ['f64x2.add', ['f64x2.add', ['f64x2.sub', ['f64x2.mul', 'ah', 'bh'], 'p'], ['f64x2.mul', 'ah', 'bl']], ['f64x2.mul', 'al', 'bh']], ['f64x2.mul', 'al', 'bl']]],
  ],
};
const vadjust = {
  name: 'vadjust', params: [['s', V128], ['err', V128], ['mode', I32]], locals: [['sp', V128], ['en', V128], ['ep', V128], ['cond', V128], ['delta', V128]], results: [V128], body: [
    ['if', ['i32.eqz', 'mode'], [['return', 's']]],
    ['set', 'sp', ['f64x2.gt', 's', ZEROV]],
    ['set', 'en', ['f64x2.lt', 'err', ZEROV]], ['set', 'ep', ['f64x2.gt', 'err', ZEROV]],
    ['if', ['i32.eq', 'mode', 1], [['set', 'cond', 'en'], ['set', 'delta', ['v128.bitselect', ONES, ONE, 'sp']]],
      [['if', ['i32.eq', 'mode', 2], [['set', 'cond', 'ep'], ['set', 'delta', ['v128.bitselect', ONE, ONES, 'sp']]],
        [['set', 'cond', ['v128.or', ['v128.and', 'en', 'sp'], ['v128.andnot', 'ep', 'sp']]], ['set', 'delta', ONES]]]]],
    ['return', ['i64x2.add', 's', ['v128.and', 'delta', 'cond']]],
  ],
};
const nz = (x) => ['f64x2.ne', x, ZEROV];
function vbin(name, fallback, build) {
  return {
    name, export: true, params: [['a', V128], ['b', V128], ['mode', I32]], locals: [['s', V128], ['err', V128], ['ok', V128], ['p', V128], ['bb', V128], ['rem', V128]], results: [V128],
    body: [...build(), ['if', ['i32.eqz', ['i64x2.all_true', 'ok']], [['return', ['call', fallback, 'a', 'b', 'mode']]]], ['return', ['call', 'vadjust', 's', 'err', 'mode']]],
  };
}
const vadd = vbin('vaddR', 'vaddS', () => [
  ['set', 's', ['f64x2.add', 'a', 'b']], ['set', 'ok', vfinite('s')],
  ['set', 'bb', ['f64x2.sub', 's', 'a']],
  ['set', 'err', ['f64x2.add', ['f64x2.sub', 'a', ['f64x2.sub', 's', 'bb']], ['f64x2.sub', 'b', 'bb']]],
]);
const vsub = vbin('vsubR', 'vsubS', () => [
  ['set', 'p', ['f64x2.neg', 'b']],
  ['set', 's', ['f64x2.add', 'a', 'p']], ['set', 'ok', vfinite('s')],
  ['set', 'bb', ['f64x2.sub', 's', 'a']],
  ['set', 'err', ['f64x2.add', ['f64x2.sub', 'a', ['f64x2.sub', 's', 'bb']], ['f64x2.sub', 'p', 'bb']]],
]);
const BIGV = splat(BIG);
const vmul = vbin('vmulR', 'vmulS', () => [
  ['set', 's', ['f64x2.mul', 'a', 'b']],
  ['set', 'ok', ['v128.and', ['v128.and', ['f64x2.lt', ['f64x2.abs', 'a'], BIGV], ['f64x2.lt', ['f64x2.abs', 'b'], BIGV]], ['v128.and', vfinite('s'), nz('s')]]],
  ['set', 'err', ['call', 'vTwoProdErr', 'a', 'b', 's']],
]);
const vdiv = vbin('vdivR', 'vdivS', () => [
  ['set', 's', ['f64x2.div', 'a', 'b']],
  ['set', 'ok', ['v128.and', ['v128.and', vfinite('s'), nz('s')], ['f64x2.le', ['f64x2.abs', 's'], BIGV]]],
  ['set', 'p', ['f64x2.mul', 's', 'b']],
  ['set', 'rem', ['f64x2.sub', ['f64x2.sub', 'a', 'p'], ['call', 'vTwoProdErr', 's', 'b', 'p']]],
  ['set', 'err', ['v128.bitselect', ['f64x2.neg', 'rem'], 'rem', ['f64x2.lt', 'b', ZEROV]]],
]);
const vsqrt2 = {
  name: 'vsqrtR', export: true, params: [['a', V128], ['mode', I32]], locals: [['s', V128], ['p', V128], ['ok', V128], ['rem', V128]], results: [V128], body: [
    ['set', 'ok', ['v128.and', ['f64x2.gt', 'a', ZEROV], ['f64x2.le', 'a', BIGV]]],
    ['if', ['i32.eqz', ['i64x2.all_true', 'ok']], [['return', ['call', 'vsqrtS', 'a', 'mode']]]],
    ['set', 's', ['f64x2.sqrt', 'a']], ['set', 'p', ['f64x2.mul', 's', 's']],
    ['set', 'rem', ['f64x2.sub', ['f64x2.sub', 'a', 'p'], ['call', 'vTwoProdErr', 's', 's', 'p']]],
    ['return', ['call', 'vadjust', 's', 'rem', 'mode']],
  ],
};
// test entry: op 0..4 = add sub mul div sqrt on the vectors at pa, pb (result at po)
const vtest = {
  name: 'vtest', export: true, params: [['op', I32], ['pa', I32], ['pb', I32], ['po', I32], ['mode', I32], ['fast', I32]], locals: [], results: [], body: [
    ['if', ['i32.eqz', 'fast'], [
      ['vstore', 'po', ['ifv', V128, ['i32.eq', 'op', 0], [['call', 'vaddS', ['vload', 'pa'], ['vload', 'pb'], 'mode']],
        [['ifv', V128, ['i32.eq', 'op', 1], [['call', 'vsubS', ['vload', 'pa'], ['vload', 'pb'], 'mode']],
          [['ifv', V128, ['i32.eq', 'op', 2], [['call', 'vmulS', ['vload', 'pa'], ['vload', 'pb'], 'mode']],
            [['ifv', V128, ['i32.eq', 'op', 3], [['call', 'vdivS', ['vload', 'pa'], ['vload', 'pb'], 'mode']],
              [['call', 'vsqrtS', ['vload', 'pa'], 'mode']]]]]]]]]],
    ], [
      ['vstore', 'po', ['ifv', V128, ['i32.eq', 'op', 0], [['call', 'vaddR', ['vload', 'pa'], ['vload', 'pb'], 'mode']],
        [['ifv', V128, ['i32.eq', 'op', 1], [['call', 'vsubR', ['vload', 'pa'], ['vload', 'pb'], 'mode']],
          [['ifv', V128, ['i32.eq', 'op', 2], [['call', 'vmulR', ['vload', 'pa'], ['vload', 'pb'], 'mode']],
            [['ifv', V128, ['i32.eq', 'op', 3], [['call', 'vdivR', ['vload', 'pa'], ['vload', 'pb'], 'mode']],
              [['call', 'vsqrtR', ['vload', 'pa'], 'mode']]]]]]]]]],
    ]],
  ],
};
function simdDefs() { return [vTwoProdErr, vadjust, vadd, vsub, vmul, vdiv, vsqrt2, vtest]; }

