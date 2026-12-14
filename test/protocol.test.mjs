import test from 'node:test';
import assert from 'node:assert/strict';
import { parseTarget, meetsTarget, setNonce, nonceHex, NONCE_OFFSET, hexToBytes } from '../src/net/protocol.mjs';

test('compact 4-byte target (XMRig convention)', () => {
  const t = parseTarget('f3220000'); // t = 0x000022f3 = 8947
  assert.equal(t.value, 0xFFFFFFFFFFFFFFFFn / (0xFFFFFFFFn / 8947n));
  assert.ok(t.difficulty > 480000 && t.difficulty < 480500);
});

test('8-byte target is little endian u64', () => {
  const t = parseTarget('0100000000000000');
  assert.equal(t.value, 1n);
  assert.throws(() => parseTarget('abc'));
});

test('meetsTarget compares the last 8 hash bytes as little endian u64', () => {
  const target = parseTarget('0000000001000000'); // 0x0000000100000000 -> hi=1 lo=0 ... bytes LE: 00 00 00 00 01 00 00 00
  assert.equal(target.value, 0x0100000000n);
  const h = new Uint8Array(32);
  h[24] = 0xff; h[25] = 0xff; h[26] = 0xff; h[27] = 0xff; // lo = 0xffffffff, hi = 0 -> below
  assert.ok(meetsTarget(h, target));
  h[28] = 1; h[29] = 0; // value = 0x1_ffffffff > target
  assert.ok(!meetsTarget(h, target));
  h.fill(0); h[28] = 1; // exactly equal to target is not below it
  assert.ok(!meetsTarget(h, target));
});

test('nonce goes at byte offset 39, little endian', () => {
  const blob = new Uint8Array(76);
  setNonce(blob, 0x01020304);
  assert.deepEqual(Array.from(blob.slice(NONCE_OFFSET, NONCE_OFFSET + 4)), [4, 3, 2, 1]);
  assert.equal(nonceHex(0x01020304), '04030201');
  assert.equal(blob[38], 0); assert.equal(blob[43], 0);
  assert.deepEqual(Array.from(hexToBytes('00ff')), [0, 255]);
});
