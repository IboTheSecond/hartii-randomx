// Hartii Labs RandomX - a tiny WebAssembly binary assembler (no dependencies, no wat2wasm).
// Imperative, stack-order emission: w.get(0).i64c(5n).op('i64.add'). Works in Node and browsers.

export const I32 = 0x7f, I64 = 0x7e, F32 = 0x7d, F64 = 0x7c, V128 = 0x7b;

const OPS = {
  'unreachable': 0x00, 'nop': 0x01, 'return': 0x0f, 'drop': 0x1a, 'select': 0x1b,
  'i32.eqz': 0x45, 'i32.eq': 0x46, 'i32.ne': 0x47, 'i32.lt_s': 0x48, 'i32.lt_u': 0x49, 'i32.gt_s': 0x4a, 'i32.gt_u': 0x4b,
  'i32.le_s': 0x4c, 'i32.le_u': 0x4d, 'i32.ge_s': 0x4e, 'i32.ge_u': 0x4f,
  'i64.eqz': 0x50, 'i64.eq': 0x51, 'i64.ne': 0x52, 'i64.lt_s': 0x53, 'i64.lt_u': 0x54, 'i64.gt_s': 0x55, 'i64.gt_u': 0x56,
  'i64.le_s': 0x57, 'i64.le_u': 0x58, 'i64.ge_s': 0x59, 'i64.ge_u': 0x5a,
  'f64.eq': 0x61, 'f64.ne': 0x62, 'f64.lt': 0x63, 'f64.gt': 0x64, 'f64.le': 0x65, 'f64.ge': 0x66,
  'i32.clz': 0x67, 'i32.ctz': 0x68, 'i32.add': 0x6a, 'i32.sub': 0x6b, 'i32.mul': 0x6c, 'i32.div_u': 0x6e, 'i32.rem_u': 0x70,
  'i32.and': 0x71, 'i32.or': 0x72, 'i32.xor': 0x73, 'i32.shl': 0x74, 'i32.shr_s': 0x75, 'i32.shr_u': 0x76, 'i32.rotl': 0x77, 'i32.rotr': 0x78,
  'i64.clz': 0x79, 'i64.ctz': 0x7a, 'i64.add': 0x7c, 'i64.sub': 0x7d, 'i64.mul': 0x7e, 'i64.div_u': 0x80, 'i64.rem_u': 0x82,
  'i64.and': 0x83, 'i64.or': 0x84, 'i64.xor': 0x85, 'i64.shl': 0x86, 'i64.shr_s': 0x87, 'i64.shr_u': 0x88, 'i64.rotl': 0x89, 'i64.rotr': 0x8a,
  'f64.abs': 0x99, 'f64.neg': 0x9a, 'f64.sqrt': 0x9f, 'f64.add': 0xa0, 'f64.sub': 0xa1, 'f64.mul': 0xa2, 'f64.div': 0xa3,
  'f64.min': 0xa4, 'f64.max': 0xa5, 'f64.copysign': 0xa6,
  'i32.wrap_i64': 0xa7, 'i64.extend_i32_s': 0xac, 'i64.extend_i32_u': 0xad, 'f64.convert_i32_s': 0xb7, 'f64.convert_i32_u': 0xb8,
  'i64.reinterpret_f64': 0xbd, 'f64.reinterpret_i64': 0xbf,
};
// SIMD (0xfd prefix) opcodes
const SIMD = {
  'v128.load': 0x00, 'v128.load64_zero': 0x5d, 'v128.store': 0x0b, 'v128.const': 0x0c, 'i8x16.shuffle': 0x0d,
  'i32x4.splat': 0x11, 'i64x2.splat': 0x12, 'f64x2.splat': 0x14,
  'i32x4.extract_lane': 0x1b, 'i32x4.replace_lane': 0x1c, 'i64x2.extract_lane': 0x1d, 'i64x2.replace_lane': 0x1e,
  'f64x2.extract_lane': 0x21, 'f64x2.replace_lane': 0x22,
  'f64x2.eq': 0x47, 'f64x2.ne': 0x48, 'f64x2.lt': 0x49, 'f64x2.gt': 0x4a, 'f64x2.le': 0x4b, 'f64x2.ge': 0x4c,
  'v128.not': 0x4d, 'v128.and': 0x4e, 'v128.andnot': 0x4f, 'v128.or': 0x50, 'v128.xor': 0x51, 'v128.bitselect': 0x52,
  'v128.any_true': 0x53,
  'i64x2.eq': 0xd6, 'i64x2.ne': 0xd7, 'i64x2.lt_s': 0xd8, 'i64x2.gt_s': 0xd9,
  'i64x2.shl': 0xcb, 'i64x2.shr_s': 0xcc, 'i64x2.shr_u': 0xcd, 'i64x2.add': 0xce, 'i64x2.sub': 0xd1, 'i64x2.mul': 0xd5,
  'i64x2.all_true': 0xc3, 'i64x2.bitmask': 0xc4,
  'f64x2.abs': 0xec, 'f64x2.neg': 0xed, 'f64x2.sqrt': 0xef, 'f64x2.add': 0xf0, 'f64x2.sub': 0xf1, 'f64x2.mul': 0xf2, 'f64x2.div': 0xf3,
  'f64x2.min': 0xf4, 'f64x2.max': 0xf5, 'f64x2.convert_low_i32x4_s': 0xfe,
  'i32x4.add': 0xae, 'i32x4.sub': 0xb1, 'i32x4.mul': 0xb5,
};
const LOADS = { 'i32.load': 0x28, 'i64.load': 0x29, 'f64.load': 0x2b, 'i32.load8_u': 0x2d, 'i32.load16_u': 0x2f, 'i64.load32_u': 0x35, 'i64.load32_s': 0x34 };
const STORES = { 'i32.store': 0x36, 'i64.store': 0x37, 'f64.store': 0x39, 'i32.store8': 0x3a, 'i32.store16': 0x3b, 'i64.store32': 0x3e };

export class W {
  constructor(cap = 1 << 15) { this.b = new Uint8Array(cap); this.n = 0; }
  reset() { this.n = 0; return this; }
  #grow(k) { if (this.n + k > this.b.length) { const nb = new Uint8Array(Math.max(this.b.length * 2, this.n + k)); nb.set(this.b); this.b = nb; } }
  u8(x) { if (this.n + 1 > this.b.length) this.#grow(1); this.b[this.n++] = x; return this; }
  u32(x) { // unsigned LEB128
    x >>>= 0;
    this.#grow(5);
    while (x >= 0x80) { this.b[this.n++] = (x & 0x7f) | 0x80; x >>>= 7; }
    this.b[this.n++] = x; return this;
  }
  s32(x) { // signed LEB128 of an int32
    x |= 0;
    this.#grow(5);
    for (;;) {
      const byte = x & 0x7f; x >>= 7;
      if ((x === 0 && !(byte & 0x40)) || (x === -1 && (byte & 0x40))) { this.b[this.n++] = byte; return this; }
      this.b[this.n++] = byte | 0x80;
    }
  }
  s64(v) { // signed LEB128 of a BigInt (wraps to int64)
    v = BigInt.asIntN(64, v);
    this.#grow(10);
    for (;;) {
      const byte = Number(v & 0x7fn); v >>= 7n;
      if ((v === 0n && !(byte & 0x40)) || (v === -1n && (byte & 0x40))) { this.b[this.n++] = byte; return this; }
      this.b[this.n++] = byte | 0x80;
    }
  }
  // i64 constant from two int32 halves (fast path, no BigInt)
  i64cLH(lo, hi) {
    this.u8(0x42);
    lo |= 0; hi |= 0;
    if (hi === (lo >> 31)) return this.s32(lo); // fits in int32 sign-extended
    this.#grow(10);
    // general: emit signed LEB of the 64-bit value from halves
    let l = lo >>> 0, h = hi | 0;
    for (;;) {
      const byte = l & 0x7f;
      // shift (h:l) right arithmetic by 7
      l = ((l >>> 7) | (h << 25)) >>> 0; h >>= 7;
      if ((h === 0 && l === 0 && !(byte & 0x40)) || (h === -1 && l === 0xffffffff && (byte & 0x40))) { this.b[this.n++] = byte; return this; }
      this.b[this.n++] = byte | 0x80;
    }
  }
  bytes(arr) { this.#grow(arr.length); this.b.set(arr, this.n); this.n += arr.length; return this; }
  // ---- instructions ----
  op(name) { const c = OPS[name]; if (c === undefined) throw new Error('no op ' + name); return this.u8(c); }
  get(i) { return this.u8(0x20).u32(i); }
  set(i) { return this.u8(0x21).u32(i); }
  tee(i) { return this.u8(0x22).u32(i); }
  i32c(x) { return this.u8(0x41).s32(x); }
  i64c(x) { return this.u8(0x42).s64(BigInt(x)); }
  f64c(x) { this.u8(0x44); const f = new Float64Array([x]); return this.bytes(new Uint8Array(f.buffer)); }
  v128c(bytes16) { this.u8(0xfd).u32(0x0c); return this.bytes(bytes16); }
  v128c64(lo, hi) { const a = new BigUint64Array([BigInt.asUintN(64, BigInt(lo)), BigInt.asUintN(64, BigInt(hi))]); return this.v128c(new Uint8Array(a.buffer)); }
  load(name, off = 0, align = 0) { const c = LOADS[name]; if (c === undefined) throw new Error('no load ' + name); return this.u8(c).u32(align).u32(off); }
  store(name, off = 0, align = 0) { const c = STORES[name]; if (c === undefined) throw new Error('no store ' + name); return this.u8(c).u32(align).u32(off); }
  simd(name) { const c = SIMD[name]; if (c === undefined) throw new Error('no simd ' + name); return this.u8(0xfd).u32(c); }
  vload(off = 0) { return this.u8(0xfd).u32(0x00).u32(4).u32(off); }
  vstore(off = 0) { return this.u8(0xfd).u32(0x0b).u32(4).u32(off); }
  vload64z(off = 0) { return this.u8(0xfd).u32(0x5d).u32(3).u32(off); }
  lane(name, l) { return this.simd(name).u8(l); }
  shuffle(lanes) { this.u8(0xfd).u32(0x0d); return this.bytes(lanes); }
  block(type = 0x40) { return this.u8(0x02).u8(type); }
  loop(type = 0x40) { return this.u8(0x03).u8(type); }
  if_(type = 0x40) { return this.u8(0x04).u8(type); }
  else_() { return this.u8(0x05); }
  end() { return this.u8(0x0b); }
  br(d) { return this.u8(0x0c).u32(d); }
  br_if(d) { return this.u8(0x0d).u32(d); }
  br_table(depths, dflt) { this.u8(0x0e).u32(depths.length); for (const d of depths) this.u32(d); return this.u32(dflt); }
  call(f) { return this.u8(0x10).u32(f); }
  result() { return this.b.subarray(0, this.n); }
}

// ---- module builder ----
function vec(w, items, fn) { w.u32(items.length); for (const it of items) fn(it); }
function name(w, s) { const b = new TextEncoder().encode(s); w.u32(b.length); w.bytes(b); }
function section(out, id, body) { out.u8(id); out.u32(body.n); out.bytes(body.result()); }

/**
 * spec: {
 *   types: [{p:[valtypes], r:[valtypes]}],
 *   imports: [{m, n, func: typeIdx} | {m, n, memory: {min, max, shared}}],
 *   funcs: [{type, locals: [[count, valtype], ...], code: Uint8Array (without trailing end)}],
 *   exports: [{n, func: absoluteFuncIdx}],
 * }
 */
export function buildModule(spec, prefixOnly = false) {
  const out = new W(1 << 16);
  out.bytes([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
  let s = new W();
  vec(s, spec.types, (t) => { s.u8(0x60); vec(s, t.p, (x) => s.u8(x)); vec(s, t.r, (x) => s.u8(x)); });
  section(out, 1, s);
  if (spec.imports && spec.imports.length) {
    s = new W();
    vec(s, spec.imports, (im) => {
      name(s, im.m); name(s, im.n);
      if (im.func !== undefined) { s.u8(0x00).u32(im.func); } else {
        const mm = im.memory;
        s.u8(0x02).u8((mm.shared ? 2 : 0) | (mm.max !== undefined ? 1 : 0)).u32(mm.min);
        if (mm.max !== undefined) s.u32(mm.max);
      }
    });
    section(out, 2, s);
  }
  s = new W();
  vec(s, spec.funcs, (f) => s.u32(f.type));
  section(out, 3, s);
  if (spec.exports && spec.exports.length) {
    s = new W();
    vec(s, spec.exports, (e) => { name(s, e.n); s.u8(0x00).u32(e.func); });
    section(out, 7, s);
  }
  if (prefixOnly) return out.result().slice();
  s = new W(1 << 16);
  vec(s, spec.funcs, (f) => {
    const body = new W(f.code.length + 64);
    vec(body, f.locals || [], (l) => { body.u32(l[0]); body.u8(l[1]); });
    body.bytes(f.code);
    body.u8(0x0b);
    s.u32(body.n); s.bytes(body.result());
  });
  section(out, 10, s);
  return out.result().slice();
}

// ---- s-expression front end (used for the fixed runtime; the hot JIT path uses W directly) ----
// Node forms: 'name' (local.get) | number (i32.const) | bigint (i64.const) | ['f64', x] | [op, ...args]
//   ['set', n, e] ['tee', n, e] ['if', cond, thenList, elseList?] ['ifv', type, cond, thenList, elseList]
//   ['block', label, list] ['loop', label, list] ['br', label] ['br_if', label, cond] ['call', idx, ...args]
//   ['load', 'i64.load', addr, off?] ['store', 'i64.store', addr, val, off?] ['drop', e] ['select', a, b, c]
//   ['lane', 'f64x2.extract_lane', v, laneNo] ['v128c', lo, hi] ['shuf', a, b, laneArray] ['memcopy', d, s, n] ['memfill', d, v, n]
//   ['return'] ['return', e]
// Statement lists are arrays of nodes; value-producing nodes inside a list must be dropped explicitly.
const OPS_BY_NAME = OPS;
export function sx(w, node, ctx) {
  if (typeof node === 'string') { w.get(ctx.local(node)); return; }
  if (typeof node === 'number') { w.i32c(node); return; }
  if (typeof node === 'bigint') { w.i64c(node); return; }
  const op = node[0];
  switch (op) {
    case 'f64': w.f64c(node[1]); return;
    case 'set': sx(w, node[2], ctx); w.set(ctx.local(node[1])); return;
    case 'tee': sx(w, node[2], ctx); w.tee(ctx.local(node[1])); return;
    case 'drop': sx(w, node[1], ctx); w.u8(0x1a); return;
    case 'select': sx(w, node[1], ctx); sx(w, node[2], ctx); sx(w, node[3], ctx); w.u8(0x1b); return;
    case 'if': case 'ifv': {
      const v = op === 'ifv'; const o = v ? 1 : 0;
      sx(w, node[1 + o], ctx);
      w.if_(v ? node[1] : 0x40);
      ctx.labels.push(null);
      for (const n of node[2 + o]) sx(w, n, ctx);
      if (node[3 + o]) { w.else_(); for (const n of node[3 + o]) sx(w, n, ctx); }
      ctx.labels.pop(); w.end(); return;
    }
    case 'block': case 'loop': {
      op === 'block' ? w.block() : w.loop();
      ctx.labels.push(node[1]);
      for (const n of node[2]) sx(w, n, ctx);
      ctx.labels.pop(); w.end(); return;
    }
    case 'br': w.br(ctx.depth(node[1])); return;
    case 'br_if': sx(w, node[2], ctx); w.br_if(ctx.depth(node[1])); return;
    case 'br_table': sx(w, node[1], ctx); w.br_table(node[2].map((l) => ctx.depth(l)), ctx.depth(node[3])); return;
    case 'call': for (let i = 2; i < node.length; i++) sx(w, node[i], ctx); w.call(ctx.func(node[1])); return;
    case 'load': sx(w, node[2], ctx); w.load(node[1], node[3] || 0); return;
    case 'store': sx(w, node[2], ctx); sx(w, node[3], ctx); w.store(node[1], node[4] || 0); return;
    case 'vload': sx(w, node[1], ctx); w.vload(node[2] || 0); return;
    case 'vstore': sx(w, node[1], ctx); sx(w, node[2], ctx); w.vstore(node[3] || 0); return;
    case 'vload64z': sx(w, node[1], ctx); w.vload64z(node[2] || 0); return;
    case 'lane': sx(w, node[2], ctx); w.lane(node[1], node[3]); return;
    case 'rlane': sx(w, node[2], ctx); sx(w, node[3], ctx); w.lane(node[1], node[4]); return;
    case 'v128c': w.v128c64(node[1], node[2]); return;
    case 'shuf': sx(w, node[1], ctx); sx(w, node[2], ctx); w.shuffle(node[3]); return;
    case 'memcopy': sx(w, node[1], ctx); sx(w, node[2], ctx); sx(w, node[3], ctx); w.u8(0xfc).u32(10).u8(0).u8(0); return;
    case 'memfill': sx(w, node[1], ctx); sx(w, node[2], ctx); sx(w, node[3], ctx); w.u8(0xfc).u32(11).u8(0); return;
    case 'return': if (node.length > 1) sx(w, node[1], ctx); w.u8(0x0f); return;
    default:
      for (let i = 1; i < node.length; i++) sx(w, node[i], ctx);
      if (OPS_BY_NAME[op] !== undefined) { w.u8(OPS_BY_NAME[op]); return; }
      if (SIMD[op] !== undefined) { w.simd(op); return; }
      throw new Error('sx: unknown node ' + op);
  }
}

/** def: {params: [[name,type]...], locals: [[name,type]...], results: [types], body: [nodes]} ; funcIndex(name)->absolute index */
export function sxFunction(def, funcIndex) {
  const names = new Map();
  [...def.params, ...def.locals].forEach(([n], i) => names.set(n, i));
  const ctx = {
    labels: [],
    local: (n) => { const i = names.get(n); if (i === undefined) throw new Error('unknown local ' + n + ' in ' + def.name); return i; },
    depth: (l) => { for (let i = ctx.labels.length - 1; i >= 0; i--) if (ctx.labels[i] === l) return ctx.labels.length - 1 - i; throw new Error('unknown label ' + l); },
    func: (f) => (typeof f === 'number' ? f : funcIndex(f)),
  };
  const w = new W(1 << 12);
  for (const n of def.body) sx(w, n, ctx);
  // group consecutive same-type locals
  const groups = [];
  for (const [, t] of def.locals) { if (groups.length && groups[groups.length - 1][1] === t) groups[groups.length - 1][0]++; else groups.push([1, t]); }
  return { p: def.params.map((x) => x[1]), r: def.results || [], locals: groups, code: w.result().slice() };
}

/**
 * Build a module from s-expression function definitions.
 * opts: {memory: {min,max,shared}, imports: [{m,n,name,params,results}], defs: [{name,params,locals,results,body,export?}]}
 */
export function sxModule(opts) {
  const imports = opts.imports || [];
  const defs = opts.defs;
  const idx = new Map();
  imports.forEach((im, i) => idx.set(im.name, i));
  defs.forEach((d, i) => idx.set(d.name, imports.length + i));
  const funcIndex = (n) => { const i = idx.get(n); if (i === undefined) throw new Error('unknown function ' + n); return i; };
  const types = [], tkey = new Map();
  const typeOf = (p, r) => { const k = p.join(',') + '>' + r.join(','); if (!tkey.has(k)) { tkey.set(k, types.length); types.push({ p, r }); } return tkey.get(k); };
  const impSpec = [];
  if (opts.memory) impSpec.push({ m: 'env', n: 'mem', memory: opts.memory });
  for (const im of imports) impSpec.push({ m: im.m || 'env', n: im.n, func: typeOf(im.params, im.results || []) });
  const funcs = defs.map((d) => { const f = sxFunction(d, funcIndex); return { type: typeOf(f.p, f.r), locals: f.locals, code: f.code }; });
  const exports = defs.filter((d) => d.export).map((d) => ({ n: d.name, func: funcIndex(d.name) }));
  return buildModule({ types, imports: impSpec, funcs, exports });
}

/** Static module prefix (everything before the code section) for a spec whose single function is generated per call. */
export function modulePrefix(spec) { return buildModule(spec, true); }
/** Append a code section holding exactly one function body (locals groups + code bytes) to a prefix. */
export function withSingleFunction(prefix, localGroups, code, scratch = new W(1 << 15)) {
  scratch.reset();
  scratch.u32(localGroups.length);
  for (const g of localGroups) { scratch.u32(g[0]); scratch.u8(g[1]); }
  scratch.bytes(code); scratch.u8(0x0b);
  const bodyLen = scratch.n;
  // code section: id, size, count(1), bodySize, body
  const hdr = new W(16); hdr.u32(bodyLen);
  const sizeW = new W(16); sizeW.u32(1 + hdr.n + bodyLen);
  const out = new Uint8Array(prefix.length + 1 + sizeW.n + 1 + hdr.n + bodyLen);
  let p = 0;
  out.set(prefix, p); p += prefix.length;
  out[p++] = 10; out.set(sizeW.result(), p); p += sizeW.n; out[p++] = 1; out.set(hdr.result(), p); p += hdr.n;
  out.set(scratch.result(), p);
  return out;
}
