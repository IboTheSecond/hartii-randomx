// Hartii Labs RandomX - Argon2d (v1.3, 1 lane, t=3, 256 MiB) block filling in WebAssembly.
import { I32, I64 } from './asm.mjs';

const M32 = 0xffffffffn;
const v = (i) => 'v' + i;
const blaMka = (x, y) => ['i64.add', ['i64.add', x, y], ['i64.shl', ['i64.mul', ['i64.and', x, M32], ['i64.and', y, M32]], 1n]];
function G(a, b, c, d) {
  return [
    ['set', v(a), blaMka(v(a), v(b))], ['set', v(d), ['i64.rotr', ['i64.xor', v(d), v(a)], 32n]],
    ['set', v(c), blaMka(v(c), v(d))], ['set', v(b), ['i64.rotr', ['i64.xor', v(b), v(c)], 24n]],
    ['set', v(a), blaMka(v(a), v(b))], ['set', v(d), ['i64.rotr', ['i64.xor', v(d), v(a)], 16n]],
    ['set', v(c), blaMka(v(c), v(d))], ['set', v(b), ['i64.rotr', ['i64.xor', v(b), v(c)], 63n]],
  ];
}
function perm(name, addr) {
  const body = [];
  for (let j = 0; j < 16; j++) body.push(['set', v(j), ['load', 'i64.load', 'z', addr(j)]]);
  body.push(...G(0, 4, 8, 12), ...G(1, 5, 9, 13), ...G(2, 6, 10, 14), ...G(3, 7, 11, 15), ...G(0, 5, 10, 15), ...G(1, 6, 11, 12), ...G(2, 7, 8, 13), ...G(3, 4, 9, 14));
  for (let j = 0; j < 16; j++) body.push(['store', 'i64.store', 'z', v(j), addr(j)]);
  return body;
}
// pointer node for word j of row/column i
const rowAddr = (j) => 8 * j; // plus row base (added below via param p)
function permFn(name, rowMode) {
  const body = [];
  const base = rowMode ? ['i32.add', 'zb', ['i32.shl', 'i', 7]] : ['i32.add', 'zb', ['i32.shl', 'i', 4]];
  body.push(['set', 'z', base]);
  const off = (j) => (rowMode ? 8 * j : 128 * (j >> 1) + 8 * (j & 1));
  for (let j = 0; j < 16; j++) body.push(['set', v(j), ['load', 'i64.load', 'z', off(j)]]);
  body.push(...G(0, 4, 8, 12), ...G(1, 5, 9, 13), ...G(2, 6, 10, 14), ...G(3, 7, 11, 15), ...G(0, 5, 10, 15), ...G(1, 6, 11, 12), ...G(2, 7, 8, 13), ...G(3, 4, 9, 14));
  for (let j = 0; j < 16; j++) body.push(['store', 'i64.store', 'z', v(j), off(j)]);
  return { name, params: [['zb', I32], ['i', I32]], locals: [['z', I32], ...Array.from({ length: 16 }, (_, j) => [v(j), I64])], body };
}

export function argonDefs() {
  const fillBlock = {
    name: 'argonBlock', params: [['mem', I32], ['prev', I32], ['ref', I32], ['cur', I32], ['xor', I32], ['zb', I32]],
    locals: [['i', I32], ['x', I64], ['pa', I32], ['pr', I32], ['pc', I32]],
    body: [
      ['set', 'pa', ['i32.add', 'mem', ['i32.shl', 'prev', 10]]], ['set', 'pr', ['i32.add', 'mem', ['i32.shl', 'ref', 10]]], ['set', 'pc', ['i32.add', 'mem', ['i32.shl', 'cur', 10]]],
      ['set', 'i', 0],
      ['block', 'd1', [['loop', 'l1', [
        ['br_if', 'd1', ['i32.ge_u', 'i', 1024]],
        ['set', 'x', ['i64.xor', ['load', 'i64.load', ['i32.add', 'pa', 'i']], ['load', 'i64.load', ['i32.add', 'pr', 'i']]]],
        ['store', 'i64.store', ['i32.add', 'zb', 'i'], 'x'],
        ['store', 'i64.store', ['i32.add', 'zb', 'i'], ['ifv', I64, 'xor', [['i64.xor', 'x', ['load', 'i64.load', ['i32.add', 'pc', 'i']]]], ['x']], 1024],
        ['set', 'i', ['i32.add', 'i', 8]], ['br', 'l1'],
      ]]]],
      ['set', 'i', 0],
      ['block', 'd2', [['loop', 'l2', [['br_if', 'd2', ['i32.ge_u', 'i', 8]], ['call', 'argonRow', 'zb', 'i'], ['set', 'i', ['i32.add', 'i', 1]], ['br', 'l2']]]]],
      ['set', 'i', 0],
      ['block', 'd3', [['loop', 'l3', [['br_if', 'd3', ['i32.ge_u', 'i', 8]], ['call', 'argonCol', 'zb', 'i'], ['set', 'i', ['i32.add', 'i', 1]], ['br', 'l3']]]]],
      ['set', 'i', 0],
      ['block', 'd4', [['loop', 'l4', [
        ['br_if', 'd4', ['i32.ge_u', 'i', 1024]],
        ['store', 'i64.store', ['i32.add', 'pc', 'i'], ['i64.xor', ['load', 'i64.load', ['i32.add', 'zb', 'i'], 1024], ['load', 'i64.load', ['i32.add', 'zb', 'i']]]],
        ['set', 'i', ['i32.add', 'i', 8]], ['br', 'l4'],
      ]]]],
    ],
  };
  // the R copy lives at zb+1024 (without xor R = x; with xor R = x ^ cur); Z at zb
  const passes = {
    name: 'argonFill', export: true, params: [['mem', I32], ['zb', I32]],
    locals: [['pass', I32], ['slice', I32], ['idx', I32], ['cur', I32], ['prev', I32], ['start', I32], ['j1', I64], ['x', I64], ['refArea', I64], ['rel', I64]],
    body: [
      ['set', 'pass', 0],
      ['block', 'dp', [['loop', 'lp', [
        ['br_if', 'dp', ['i32.ge_u', 'pass', 3]],
        ['set', 'slice', 0],
        ['block', 'ds', [['loop', 'ls', [
          ['br_if', 'ds', ['i32.ge_u', 'slice', 4]],
          ['set', 'idx', ['ifv', I32, ['i32.and', ['i32.eqz', 'pass'], ['i32.eqz', 'slice']], [2], [0]]],
          ['block', 'di', [['loop', 'li', [
            ['br_if', 'di', ['i32.ge_u', 'idx', 65536]],
            ['set', 'cur', ['i32.add', ['i32.shl', 'slice', 16], 'idx']],
            ['set', 'prev', ['ifv', I32, 'cur', [['i32.sub', 'cur', 1]], [262143]]],
            ['set', 'j1', ['load', 'i64.load32_u', ['i32.add', 'mem', ['i32.shl', 'prev', 10]]]],
            ['set', 'refArea', ['ifv', I64, 'pass',
              [['i64.add', 196607n, ['i64.extend_i32_u', 'idx']]],
              [['ifv', I64, 'slice', [['i64.add', ['i64.extend_i32_u', ['i32.shl', 'slice', 16]], ['i64.sub', ['i64.extend_i32_u', 'idx'], 1n]]], [['i64.sub', ['i64.extend_i32_u', 'idx'], 1n]]]]]],
            ['set', 'x', ['i64.shr_u', ['i64.mul', 'j1', 'j1'], 32n]],
            ['set', 'rel', ['i64.sub', ['i64.sub', 'refArea', 1n], ['i64.shr_u', ['i64.mul', 'refArea', 'x'], 32n]]],
            ['set', 'start', ['ifv', I32, 'pass', [['ifv', I32, ['i32.eq', 'slice', 3], [0], [['i32.shl', ['i32.add', 'slice', 1], 16]]]], [0]]],
            ['call', 'argonBlock', 'mem', 'prev', ['i32.and', ['i32.wrap_i64', ['i64.add', ['i64.extend_i32_u', 'start'], 'rel']], 262143], 'cur', ['i32.ne', 'pass', 0], 'zb'],
            ['set', 'idx', ['i32.add', 'idx', 1]], ['br', 'li'],
          ]]]],
          ['set', 'slice', ['i32.add', 'slice', 1]], ['br', 'ls'],
        ]]]],
        ['set', 'pass', ['i32.add', 'pass', 1]], ['br', 'lp'],
      ]]]],
    ],
  };
  return [permFn('argonRow', true), permFn('argonCol', false), fillBlock, passes];
}
