// End to end for the native miner: local mock pool, native `hartii-rx mine` as the client, and an independent
// verifier (our WASM engine) that re-hashes every submitted nonce. No real pool, no real wallet (dummy address).
// Usage: node test/native-e2e.mjs [path-to-hartii-rx.exe] [--full]
import net from 'node:net';
import { spawn } from 'node:child_process';
import { WasmEngine, createMemory, memoryPlan } from '../src/wasm/api.mjs';
import { hexToBytes, bytesToHex, meetsTarget, parseTarget, setNonce } from '../src/net/protocol.mjs';

const exe = process.argv[2] && !process.argv[2].startsWith('--') ? process.argv[2] : new URL('../native/target/release/hartii-rx.exe', import.meta.url).pathname.replace(/^\//, '');
const full = process.argv.includes('--full');
const seed = 'ab'.repeat(32);
const blobHex = Array.from({ length: 76 }, (_, i) => (i * 7 + 1) & 255).map((x) => x.toString(16).padStart(2, '0')).join('');
const target = 'ffffff0f'; // difficulty 16
const plan = memoryPlan(1, false);
const eng = new WasmEngine(createMemory(plan), plan, 0);
eng.fillCache(hexToBytes(seed)); eng.prepareSeed(hexToBytes(seed));
const verifier = eng.hasher();
let checked = 0, bad = 0, okCount = 0;
const server = net.createServer((sock) => {
  sock.on('error', () => {});
  let buf = '';
  sock.on('data', (d) => {
    buf += d; let i;
    while ((i = buf.indexOf('\n')) >= 0) {
      const msg = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1);
      if (msg.method === 'login') sock.write(JSON.stringify({ id: msg.id, jsonrpc: '2.0', error: null, result: { id: 's', status: 'OK', job: { blob: blobHex, job_id: 'j1', target, seed_hash: seed, height: 1, algo: 'rx/0' } } }) + '\n');
      else if (msg.method === 'submit') {
        const blob = hexToBytes(blobHex);
        setNonce(blob, parseInt(msg.params.nonce.match(/../g).reverse().join(''), 16));
        const h = verifier.hash(blob);
        const ok = bytesToHex(h) === msg.params.result && meetsTarget(h, parseTarget(target));
        checked++; if (!ok) bad++; else okCount++;
        sock.write(JSON.stringify(ok ? { id: msg.id, jsonrpc: '2.0', error: null, result: { status: 'OK' } } : { id: msg.id, jsonrpc: '2.0', error: { code: -1, message: 'Low difficulty share' } }) + '\n');
      }
    }
  });
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const args = ['mine', '--pool', `127.0.0.1:${server.address().port}`, '--wallet', '4' + 'A'.repeat(94), '--threads', '2', ...(full ? [] : ['--light'])];
const child = spawn(exe, args, { stdio: ['ignore', 'pipe', 'inherit'] });
child.stdout.on('data', (d) => process.stdout.write(d));
const deadline = Date.now() + (full ? 120000 : 90000);
while (okCount < 3 && Date.now() < deadline) await new Promise((r) => setTimeout(r, 300));
child.kill();
server.close();
console.log(`verifier checked ${checked} shares, accepted ${okCount}, bad ${bad}`);
process.exit(okCount >= 3 && bad === 0 ? 0 : 1);
