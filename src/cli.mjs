#!/usr/bin/env node
// Hartii Labs RandomX miner - command line. Usage: node src/cli.mjs <bench|test|mine> [options]
import os from 'node:os';
import { createLightHasher, fillCache, makeCache, CACHE_WORDS, RandomXVM } from './engine/randomx.mjs';
import { initDatasetItem } from './engine/superscalar.mjs';
import { HASH_VECTORS, CACHE_WORDS_000, DATASET_ITEMS_000 } from './vectors.mjs';
import { hexToBytes, bytesToHex, parseTarget, secondsPerShare } from './net/protocol.mjs';
import { wasmSupported } from './wasm/runtime.mjs';
import { wasmSelfCheck } from './wasm/selfcheck.mjs';

const VERSION = '0.2.0';
const enc = new TextEncoder();

function parseArgs(argv) {
  const o = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a.startsWith('--')) {
      const k = a.slice(2);
      if (['tls', 'full', 'light', 'skip-fill', 'no-selfcheck', 'solo', 'per-core', 'no-pin', 'no-large-pages', 'rwx'].includes(k)) o[k] = true; else o[k] = argv[++i];
    } else o._.push(a);
  }
  return o;
}
const defaultThreads = () => Math.max(1, os.cpus().length - 2);
const fmt = (x) => (x >= 100 ? x.toFixed(0) : x.toFixed(2));

/** 'wasm' or 'js'. Auto: wasm when supported and its startup self-check passes, else js. */
function resolveEngine(o, quiet) {
  if (o.engine === 'js') return 'js';
  if (o.engine && o.engine !== 'wasm') { console.error('--engine must be js or wasm'); process.exit(2); }
  if (!wasmSupported()) {
    if (o.engine === 'wasm') { console.error('wasm engine needs WebAssembly SIMD, shared memory and bulk memory (Node 20+).'); process.exit(2); }
    return 'js';
  }
  if (o.engine === 'wasm' && o['no-selfcheck']) return 'wasm';
  const r = wasmSelfCheck();
  if (!quiet) console.log(r.ok ? `wasm engine self-check passed (official vectors, ${(r.ms / 1000).toFixed(1)} s)` : `wasm engine self-check FAILED (${r.reason}); using the js engine`);
  if (!r.ok && o.engine === 'wasm') process.exit(1);
  return r.ok ? 'wasm' : 'js';
}

async function cmdTestWasm(o) {
  const { WasmEngine, createMemory, memoryPlan } = await import('./wasm/api.mjs');
  const full = !!o.full;
  let fails = 0;
  const check = (ok, what) => { if (!ok) fails++; console.log(`${ok ? 'PASS' : 'FAIL'} ${what}`); };
  const keys = [...new Set(HASH_VECTORS.map((v) => v.key))];
  let eng, miner = null;
  if (full) {
    const { Miner } = await import('./node/miner.mjs');
    miner = new Miner({ threads: Number(o.threads) || defaultThreads(), mode: 'full', engine: 'wasm', extraContexts: 1 });
    miner.on('status', (s) => console.log(s));
    eng = miner.mainEngine();
  } else {
    const plan = memoryPlan(1, false);
    eng = new WasmEngine(createMemory(plan), plan, 0);
  }
  for (const key of keys) {
    const kb = enc.encode(key);
    const t = Date.now();
    if (full) await miner.setSeed(bytesToHex(kb)); else eng.fillCache(kb);
    console.log(`wasm cache${full ? ' + dataset' : ''} for "${key}" built in ${((Date.now() - t) / 1000).toFixed(1)} s`);
    eng.prepareSeed(kb);
    if (key === 'test key 000') {
      const u = new BigUint64Array(eng.mem.buffer, eng.plan.cacheBase, eng.cacheWords / 2);
      for (const [idx, exp] of CACHE_WORDS_000) check(u[idx] === exp, 'cache word ' + idx);
      for (const [item, exp] of DATASET_ITEMS_000) { const it = eng.datasetItem(item); check(((BigInt(it[1] >>> 0) << 32n) | BigInt(it[0] >>> 0)) === exp, 'dataset item ' + item); }
      if (full) { const d = eng.datasetView(); for (const [item, exp] of DATASET_ITEMS_000) check(((BigInt(d[item * 16 + 1] >>> 0) << 32n) | BigInt(d[item * 16] >>> 0)) === exp, 'filled dataset item ' + item); }
    }
    const vm = eng.hasher();
    for (const v of HASH_VECTORS.filter((x) => x.key === key)) {
      const input = v.inputHex ? hexToBytes(v.inputHex) : enc.encode(v.input);
      const t1 = Date.now(); const got = bytesToHex(vm.hash(input));
      check(got === v.hash, `hash ${v.name} (${full ? 'full' : 'light'} mode, ${Date.now() - t1} ms)${got === v.hash ? '' : ' got ' + got}`);
    }
  }
  if (miner) {
    // threads mine real shares from the shared dataset; the main thread must reproduce every hash
    const { setNonce } = await import('./net/protocol.mjs');
    const shares = [];
    miner.on('share', (s) => shares.push(s));
    const blobHex = Array.from({ length: 76 }, (_, i) => (i * 5 + 3) & 255).map((x) => x.toString(16).padStart(2, '0')).join('');
    miner.setJob({ jobId: 'selftest', blob: blobHex, target: 'ffffffff' });
    const dl = Date.now() + 90000;
    while (shares.length < 4 && Date.now() < dl) await new Promise((r) => setTimeout(r, 250));
    miner.stop();
    check(shares.length >= 4, 'worker threads produced shares (' + shares.length + ')');
    const vm = eng.hasher();
    for (const s of shares.slice(0, 4)) {
      const blob = hexToBytes(blobHex);
      setNonce(blob, parseInt(s.nonce.match(/../g).reverse().join(''), 16));
      check(bytesToHex(vm.hash(blob)) === s.result, 'worker share nonce ' + s.nonce + ' reproduced by the main thread');
    }
    await miner.terminate();
  }
  console.log(fails ? `${fails} FAILED` : 'all vectors pass (wasm engine)');
  process.exitCode = fails ? 1 : 0;
}

function cmdTest() {
  let fails = 0;
  const caches = new Map();
  for (const v of HASH_VECTORS) {
    if (!caches.has(v.key)) {
      const t = Date.now();
      const mem = new Int32Array(CACHE_WORDS);
      fillCache(enc.encode(v.key), mem);
      caches.set(v.key, { mem, cache: makeCache(enc.encode(v.key), mem) });
      console.log(`cache for "${v.key}" built in ${((Date.now() - t) / 1000).toFixed(1)} s`);
      if (v.key === 'test key 000') {
        const u = new BigUint64Array(mem.buffer);
        for (const [idx, exp] of CACHE_WORDS_000) {
          const ok = u[idx] === exp; if (!ok) fails++;
          console.log(`${ok ? 'PASS' : 'FAIL'} cache word ${idx}`);
        }
        const out = new Int32Array(16), st = new Int32Array(16), c = caches.get(v.key).cache;
        for (const [item, exp] of DATASET_ITEMS_000) {
          initDatasetItem(c.mem, c.comp, item, out, 0, st);
          const got = (BigInt(out[1] >>> 0) << 32n) | BigInt(out[0] >>> 0);
          const ok = got === exp; if (!ok) fails++;
          console.log(`${ok ? 'PASS' : 'FAIL'} dataset item ${item}`);
        }
      }
    }
    const vm = new RandomXVM({ cache: caches.get(v.key).cache });
    const input = v.inputHex ? hexToBytes(v.inputHex) : enc.encode(v.input);
    const t = Date.now();
    const got = bytesToHex(vm.hash(input));
    const ok = got === v.hash; if (!ok) fails++;
    console.log(`${ok ? 'PASS' : 'FAIL'} hash ${v.name} (${Date.now() - t} ms)${ok ? '' : ' got ' + got}`);
  }
  console.log(fails ? `${fails} FAILED` : 'all vectors pass');
  process.exitCode = fails ? 1 : 0;
}

async function cmdBench(o) {
  const engine = resolveEngine(o);
  if (engine === 'wasm') return cmdBenchWasm(o);
  console.log('engine: js (pure JavaScript reference engine)');
  const threads = Number(o.threads) || defaultThreads();
  console.log(`hartii-randomx ${VERSION} bench, node ${process.version}, ${os.cpus()[0].model.trim()}, ${os.cpus().length} threads, ${(os.totalmem() / 2 ** 30).toFixed(1)} GiB RAM`);
  let t = Date.now();
  const key = enc.encode('bench key');
  const mem = new Int32Array(CACHE_WORDS);
  fillCache(key, mem);
  console.log(`Argon2d cache fill (1 thread): ${((Date.now() - t) / 1000).toFixed(1)} s`);
  const cache = makeCache(key, mem);
  const out = new Int32Array(16), st = new Int32Array(16);
  for (let i = 0; i < 2000; i++) initDatasetItem(cache.mem, cache.comp, i, out, 0, st); // warm up
  t = process.hrtime.bigint();
  const N = 20000;
  for (let i = 0; i < N; i++) initDatasetItem(cache.mem, cache.comp, 5000 + i, out, 0, st);
  const us = Number(process.hrtime.bigint() - t) / N / 1000;
  console.log(`dataset item: ${us.toFixed(1)} us/item/thread -> full dataset (34078718 items) ~ ${(34078718 * us / 1e6 / threads).toFixed(0)} s on ${threads} threads`);
  const vm = new RandomXVM({ cache });
  const input = enc.encode('bench');
  vm.hash(input);
  t = Date.now(); let n = 0;
  while (Date.now() - t < 8000) { vm.hash(input); n++; }
  console.log(`light mode (cache only), 1 thread: ${(n * 1000 / (Date.now() - t)).toFixed(2)} H/s`);
  if (o.full) {
    const { Miner } = await import('./node/miner.mjs');
    const m = new Miner({ threads, mode: 'full', skipFill: !!o['skip-fill'] });
    m.on('status', (s) => console.log(s));
    await m.setSeed(bytesToHex(key));
    m.setJob({ jobId: 'bench', blob: '00'.repeat(76), target: '00000001' });
    const secs = Number(o.seconds) || 30;
    await new Promise((r) => setTimeout(r, (Number(o.warmup) || 5) * 1000));
    let sum = 0, k = 0;
    for (let i = 0; i < secs / 5; i++) { await new Promise((r) => setTimeout(r, 5000)); sum += m.hashrate(); k++; console.log(`full mode, ${threads} threads: ${fmt(m.hashrate())} H/s`); }
    console.log(`full mode average: ${fmt(sum / k)} H/s (${threads} threads)`);
    m.stop(); await m.terminate();
  } else console.log('add --full to build the 2 GiB dataset and measure multi-thread full-mode H/s (takes minutes)');
}

async function cmdBenchWasm(o) {
  const { WasmEngine, createMemory, memoryPlan } = await import('./wasm/api.mjs');
  const threads = Number(o.threads) || defaultThreads();
  console.log(`hartii-randomx ${VERSION} bench (wasm engine), node ${process.version}, ${os.cpus()[0].model.trim()}, ${os.cpus().length} threads, ${(os.totalmem() / 2 ** 30).toFixed(1)} GiB RAM`);
  const key = enc.encode('bench key');
  const plan = memoryPlan(1, false);
  const eng = new WasmEngine(createMemory(plan), plan, 0);
  let t = Date.now();
  eng.fillCache(key);
  console.log(`Argon2d cache fill (1 thread): ${((Date.now() - t) / 1000).toFixed(2)} s`);
  t = Date.now();
  eng.prepareSeed(key);
  console.log(`SuperscalarHash programs generated and compiled: ${Date.now() - t} ms`);
  const spad = plan.threadBase(0) + 0x10000;
  eng.ss.fill(0, 32768, spad); // warm up (tier-up)
  eng.ss.fill(0, 32768, spad);
  t = process.hrtime.bigint();
  const R = 8;
  for (let i = 0; i < R; i++) eng.ss.fill(1000 * i, 1000 * i + 32768, spad);
  const us = Number(process.hrtime.bigint() - t) / (R * 32768) / 1000;
  console.log(`dataset item: ${us.toFixed(2)} us/item/thread -> full dataset (34078718 items) ~ ${(34078718 * us / 1e6 / threads).toFixed(0)} s on ${threads} threads`);
  const vm = eng.hasher(o['wasm-vm'] || 'interp');
  const input = enc.encode('bench');
  vm.hash(input); vm.hash(input);
  for (const k in vm.stats) vm.stats[k] = 0;
  t = Date.now(); let n = 0;
  while (Date.now() - t < 8000) { vm.hash(input); n++; }
  const el = Date.now() - t;
  console.log(`light mode (cache only), 1 thread: ${(n * 1000 / el).toFixed(2)} H/s`);
  console.log(`  per hash: programs ${(vm.stats.run / n).toFixed(1)} ms (VM, including dataset items in light mode), decode ${(vm.stats.prep / n).toFixed(2)} ms, AES ${(vm.stats.aes / n).toFixed(2)} ms, blake2b ${(vm.stats.blake / n).toFixed(2)} ms`);
  if (o.full) {
    const { Miner } = await import('./node/miner.mjs');
    const m = new Miner({ threads, mode: 'full', engine: 'wasm', skipFill: !!o['skip-fill'], vm: o['wasm-vm'] });
    m.on('status', (s) => console.log(s));
    const tb = Date.now();
    await m.setSeed(bytesToHex(key));
    console.log(`cache + dataset ready in ${((Date.now() - tb) / 1000).toFixed(1)} s`);
    m.setJob({ jobId: 'bench', blob: '00'.repeat(76), target: '00000001' });
    const secs = Number(o.seconds) || 30;
    await new Promise((r) => setTimeout(r, (Number(o.warmup) || 8) * 1000));
    let sum = 0, k = 0;
    for (let i = 0; i < secs / 5; i++) { await new Promise((r) => setTimeout(r, 5000)); sum += m.hashrate(); k++; console.log(`full mode, ${threads} threads: ${fmt(m.hashrate())} H/s`); }
    console.log(`full mode average: ${fmt(sum / k)} H/s (${threads} threads)`);
    if (o.solo) {
      m.stop(); await new Promise((r) => setTimeout(r, 1000));
      m.workers[0].postMessage({ type: 'job', jobId: 'solo', blobHex: '00'.repeat(76), target: { hi: 0, lo: 1 }, nonceStart: 0, step: 1 });
      await new Promise((r) => setTimeout(r, 6000));
      let s2 = 0, k2 = 0;
      for (let i = 0; i < 4; i++) { await new Promise((r) => setTimeout(r, 5000)); s2 += m.rates[0]; k2++; }
      console.log(`full mode, 1 thread alone: ${fmt(s2 / k2)} H/s`);
    }
    m.stop(); await m.terminate();
  } else console.log('add --full to build the 2 GiB dataset and measure multi-thread full-mode H/s');
}

async function cmdMine(o) {
  const wallet = o.wallet;
  if (!wallet) { console.error('mine needs --wallet <your Monero address>. Nothing was started.'); process.exit(2); }
  if (!/^[48][1-9A-HJ-NP-Za-km-z]{94}$|^4[1-9A-HJ-NP-Za-km-z]{105}$/.test(wallet)) { console.error('that does not look like a Monero address (95 chars starting with 4 or 8). Nothing was started.'); process.exit(2); }
  if (!o.pool) { console.error('mine needs --pool host:port'); process.exit(2); }
  const [host, portStr] = o.pool.split(':');
  const port = Number(portStr);
  const threads = Number(o.threads) || defaultThreads();
  const mode = o.light ? 'light' : 'full';
  const engine = resolveEngine(o);
  const minutes = Number(o.minutes) || 0;
  const login = o.diff ? `${wallet}+${o.diff}` : wallet;
  const { MiningSession } = await import('./node/session.mjs');
  const session = new MiningSession({ host, port, login, pass: o.worker || 'hartii', useTls: !!o.tls, threads, mode, engine, vm: o['wasm-vm'] });
  const started = Date.now();
  const log = (s) => console.log(`[${new Date().toISOString().slice(11, 19)}] ${s}`);
  session.on('log', log);
  session.on('accepted', () => log(`share ACCEPTED (${session.accepted} accepted / ${session.rejected} rejected)`));
  session.on('rejected', (i) => log(`share REJECTED ${i.error || JSON.stringify(i.res)}`));
  session.on('disconnected', () => { log('pool connection lost, exiting'); process.exit(1); });
  log(`hartii-randomx ${VERSION}: ${engine} engine, ${mode} mode, ${threads} threads, pool ${host}:${port}${o.diff ? ' (fixed diff ' + o.diff + ')' : ''}`);
  await session.start();
  log('logged in');
  if (host.includes('supportxmr')) log(`pool stats: https://supportxmr.com/api/miner/${wallet}/stats  (dashboard: https://www.supportxmr.com/#/dashboard , paste your address)`);
  else log('check your address on the pool web dashboard for ' + host);
  const tick = setInterval(() => {
    const hr = session.hashrate();
    const eta = hr > 0 && session.difficulty ? ' | ~' + fmt(secondsPerShare(session.difficulty, hr)) + ' s/share expected at diff ' + fmt(session.difficulty) : '';
    log(`${fmt(hr)} H/s | shares ${session.accepted} ok / ${session.rejected} rejected | height ${session.height || '-'}${eta}`);
    if (minutes && Date.now() - started > minutes * 60000) { log('time limit reached, stopping'); clearInterval(tick); session.stop().then(() => process.exit(0)); }
  }, 15000);
  process.on('SIGINT', () => { session.stop().then(() => process.exit(0)); });
}

/** Run the native binary (native/ crate) for test|bench|mine. Returns its exit code, or null when it is not available (caller falls back to wasm). */
async function runNative(cmd, o) {
  const { existsSync } = await import('node:fs');
  const { spawnSync } = await import('node:child_process');
  const { fileURLToPath } = await import('node:url');
  const exe = process.platform === 'win32' ? 'hartii-rx.exe' : 'hartii-rx';
  const bin = o['native-path'] || process.env.HARTII_RX_NATIVE || fileURLToPath(new URL('../native/target/release/' + exe, import.meta.url));
  if (!existsSync(bin)) { console.log(`native engine not built (${bin}). Build it: cd native && cargo build --release --offline. Falling back to wasm.`); return null; }
  if (o.tls) { console.log('the native engine has no TLS (plain TCP only). Falling back to wasm for --tls.'); return null; }
  if (!['test', 'bench', 'mine'].includes(cmd)) return null;
  const drop = new Set(['--engine', '--native-path', '--wasm-vm']); // flags with a value that the native binary does not know
  const dropBool = new Set(['--solo', '--no-selfcheck', '--skip-fill']);
  const raw = process.argv.slice(2), args = [];
  for (let i = 0; i < raw.length; i++) {
    if (drop.has(raw[i])) { i++; continue; }
    if (dropBool.has(raw[i])) continue;
    args.push(raw[i]);
  }
  const r = spawnSync(bin, args, { stdio: 'inherit' });
  if (r.error) { console.log('native engine failed to start: ' + r.error.message + '. Falling back to wasm.'); return null; }
  return r.status ?? 1;
}

const o = parseArgs(process.argv.slice(2));
const cmd = o._[0];
if (o.engine === 'native') {
  const code = await runNative(cmd, o);
  if (code !== null) process.exit(code);
  o.engine = 'wasm';
}
if (cmd === 'test') { if (o.engine === 'js') cmdTest(); else if (o.engine === 'wasm' || wasmSupported()) await cmdTestWasm(o); else cmdTest(); }
else if (cmd === 'bench') await cmdBench(o);
else if (cmd === 'mine') await cmdMine(o);
else console.log(`hartii-randomx ${VERSION}\n  node src/cli.mjs test [--engine native|js|wasm] [--full]\n  node src/cli.mjs bench [--engine native|js|wasm] [--full] [--threads N] [--seconds S] [--solo]\n  node src/cli.mjs mine --pool host:port --wallet <addr> [--threads N] [--minutes M] [--engine native|js|wasm] [--wasm-vm interp|jit] [--light] [--diff D] [--tls]`);
