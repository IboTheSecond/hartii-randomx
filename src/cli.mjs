#!/usr/bin/env node
// Hartii Labs RandomX miner - command line. Usage: node src/cli.mjs <bench|test|mine> [options]
import os from 'node:os';
import { createLightHasher, fillCache, makeCache, CACHE_WORDS, RandomXVM } from './engine/randomx.mjs';
import { initDatasetItem } from './engine/superscalar.mjs';
import { HASH_VECTORS, CACHE_WORDS_000, DATASET_ITEMS_000 } from './vectors.mjs';
import { hexToBytes, bytesToHex, parseTarget, secondsPerShare } from './net/protocol.mjs';

const VERSION = '0.1.0';
const enc = new TextEncoder();

function parseArgs(argv) {
  const o = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a.startsWith('--')) {
      const k = a.slice(2);
      if (['tls', 'full', 'light'].includes(k)) o[k] = true; else o[k] = argv[++i];
    } else o._.push(a);
  }
  return o;
}
const defaultThreads = () => Math.max(1, os.cpus().length - 2);
const fmt = (x) => (x >= 100 ? x.toFixed(0) : x.toFixed(2));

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
    const m = new Miner({ threads, mode: 'full' });
    m.on('status', (s) => console.log(s));
    await m.setSeed(bytesToHex(key));
    m.setJob({ jobId: 'bench', blob: '00'.repeat(76), target: '00000001' });
    const secs = Number(o.seconds) || 30;
    await new Promise((r) => setTimeout(r, 5000));
    let sum = 0, k = 0;
    for (let i = 0; i < secs / 5; i++) { await new Promise((r) => setTimeout(r, 5000)); sum += m.hashrate(); k++; console.log(`full mode, ${threads} threads: ${fmt(m.hashrate())} H/s`); }
    console.log(`full mode average: ${fmt(sum / k)} H/s (${threads} threads)`);
    m.stop(); await m.terminate();
  } else console.log('add --full to build the 2 GiB dataset and measure multi-thread full-mode H/s (takes minutes)');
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
  const minutes = Number(o.minutes) || 0;
  const login = o.diff ? `${wallet}+${o.diff}` : wallet;
  const { Miner } = await import('./node/miner.mjs');
  const { StratumClient } = await import('./net/stratum.mjs');
  const miner = new Miner({ threads, mode });
  const client = new StratumClient({ host, port, login, pass: o.worker || 'hartii', useTls: !!o.tls });
  let accepted = 0, rejected = 0, lastJob = null, curJobId = null, curDiff = 0, height = 0;
  const started = Date.now();
  const log = (s) => console.log(`[${new Date().toISOString().slice(11, 19)}] ${s}`);
  miner.on('status', log);
  miner.on('error', (e) => log('worker error: ' + e.message));
  miner.on('share', async (s) => {
    if (s.jobId !== curJobId) { log('stale share dropped'); return; }
    log(`share found (nonce ${s.nonce}), submitting`);
    const ok = await client.submit(s.jobId, s.nonce, s.result);
    if (ok) accepted++; else rejected++;
  });
  client.on('accepted', () => log(`share ACCEPTED (${accepted + 1} accepted / ${rejected} rejected)`));
  client.on('rejected', (i) => log(`share REJECTED ${i.error || JSON.stringify(i.res)}`));
  client.on('error', (e) => log('pool error: ' + e.message));
  client.on('disconnected', () => { log('pool connection lost, exiting'); process.exit(1); });
  client.on('job', async (j) => {
    lastJob = j; curJobId = j.jobId; height = j.height;
    const t = parseTarget(j.target); curDiff = t.difficulty;
    await miner.setSeed(j.seedHash);
    if (curJobId === j.jobId) miner.setJob({ jobId: j.jobId, blob: j.blob, target: j.target });
  });
  log(`hartii-randomx ${VERSION}: ${mode} mode, ${threads} threads, pool ${host}:${port}${o.diff ? ' (fixed diff ' + o.diff + ')' : ''}`);
  await client.connect();
  log('logged in');
  const base = host.includes('supportxmr') ? `https://supportxmr.com/api/miner/${wallet}/stats` : null;
  if (base) log('pool stats: ' + base + '  (dashboard: https://www.supportxmr.com/#/dashboard , paste your address)');
  else log('check your address on the pool web dashboard for ' + host);
  const tick = setInterval(() => {
    const hr = miner.hashrate();
    const eta = hr > 0 && curDiff ? ' | ~' + fmt(secondsPerShare(curDiff, hr)) + ' s/share expected at diff ' + fmt(curDiff) : '';
    log(`${fmt(hr)} H/s | shares ${accepted} ok / ${rejected} rejected | height ${height || '-'}${eta}`);
    if (minutes && Date.now() - started > minutes * 60000) { log('time limit reached, stopping'); clearInterval(tick); miner.stop(); client.close(); miner.terminate().then(() => process.exit(0)); }
  }, 15000);
  process.on('SIGINT', () => { miner.stop(); client.close(); process.exit(0); });
}

const o = parseArgs(process.argv.slice(2));
const cmd = o._[0];
if (cmd === 'test') cmdTest();
else if (cmd === 'bench') await cmdBench(o);
else if (cmd === 'mine') await cmdMine(o);
else console.log(`hartii-randomx ${VERSION}\n  node src/cli.mjs test\n  node src/cli.mjs bench [--full] [--threads N] [--seconds S]\n  node src/cli.mjs mine --pool host:port --wallet <addr> [--threads N] [--minutes M] [--light] [--diff D] [--tls]`);
