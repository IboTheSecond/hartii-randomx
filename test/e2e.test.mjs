// End to end against a local mock pool: real stratum, real worker threads, light mode, easy target (difficulty 16).
// The mock pool independently re-hashes every submitted nonce and only accepts correct results.
// Slow (one Argon2d fill): about 1 minute.
import test from 'node:test';
import assert from 'node:assert/strict';
import net from 'node:net';
import { MiningSession } from '../src/node/session.mjs';
import { RandomXVM, makeCache } from '../src/engine/randomx.mjs';
import { hexToBytes, bytesToHex, meetsTarget, parseTarget, setNonce } from '../src/net/protocol.mjs';

test('mines shares that an independent verifier accepts', async () => {
  const seed = 'ab'.repeat(32);
  const blobHex = Array.from({ length: 76 }, (_, i) => (i * 7 + 1) & 255).map((x) => x.toString(16).padStart(2, '0')).join('');
  const target = 'ffffff0f'; // difficulty 16: the wasm engine finds shares faster than the slow JS verifier can check them
  let session, verifier, checked = 0, bad = 0;
  const server = net.createServer((sock) => {
    sock.on('error', () => {});
    let buf = '';
    sock.on('data', (d) => {
      buf += d; let i;
      while ((i = buf.indexOf('\n')) >= 0) {
        const msg = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1);
        if (msg.method === 'login') sock.write(JSON.stringify({ id: msg.id, jsonrpc: '2.0', error: null, result: { id: 's', status: 'OK', job: { blob: blobHex, job_id: 'j1', target, seed_hash: seed, height: 1, algo: 'rx/0' } } }) + '\n');
        else if (msg.method === 'submit') {
          // the miner's cache is shared memory and is complete by the time a share exists
          verifier ??= new RandomXVM({ cache: makeCache(hexToBytes(seed), session.miner.cacheView()) });
          const blob = hexToBytes(blobHex);
          setNonce(blob, parseInt(msg.params.nonce.match(/../g).reverse().join(''), 16));
          const h = verifier.hash(blob);
          const ok = bytesToHex(h) === msg.params.result && meetsTarget(h, parseTarget(target));
          checked++; if (!ok) bad++;
          sock.write(JSON.stringify(ok ? { id: msg.id, jsonrpc: '2.0', error: null, result: { status: 'OK' } } : { id: msg.id, jsonrpc: '2.0', error: { code: -1, message: 'Low difficulty share' } }) + '\n');
        }
      }
    });
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  session = new MiningSession({ host: '127.0.0.1', port: server.address().port, login: 'TEST', threads: 1, mode: 'light' });
  await session.start();
  const deadline = Date.now() + 240000;
  while (session.accepted < 2 && Date.now() < deadline) await new Promise((r) => setTimeout(r, 500));
  await session.stop();
  server.close();
  assert.ok(session.accepted >= 2, 'accepted shares: ' + session.accepted);
  assert.equal(session.rejected, 0);
  assert.equal(bad, 0);
  assert.ok(checked >= 2);
});
