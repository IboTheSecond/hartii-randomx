import test from 'node:test';
import assert from 'node:assert/strict';
import net from 'node:net';
import { StratumClient } from '../src/net/stratum.mjs';

function mockPool(onSubmit) {
  const seen = [];
  const server = net.createServer((sock) => {
    let buf = '';
    sock.on('data', (d) => {
      buf += d;
      let i;
      while ((i = buf.indexOf('\n')) >= 0) {
        const msg = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1);
        seen.push(msg);
        if (msg.method === 'login') {
          sock.write(JSON.stringify({ id: msg.id, jsonrpc: '2.0', error: null, result: { id: 'sess1', status: 'OK', job: { blob: '00'.repeat(76), job_id: 'j1', target: 'f3220000', seed_hash: 'ab'.repeat(32), height: 5, algo: 'rx/0' } } }) + '\n');
          setTimeout(() => sock.write(JSON.stringify({ jsonrpc: '2.0', method: 'job', params: { blob: '11'.repeat(76), job_id: 'j2', target: '0100000000000000', seed_hash: 'ab'.repeat(32) } }) + '\n'), 50);
        } else if (msg.method === 'submit') sock.write(JSON.stringify(onSubmit(msg)) + '\n');
        else if (msg.method === 'keepalived') sock.write(JSON.stringify({ id: msg.id, jsonrpc: '2.0', error: null, result: { status: 'KEEPALIVED' } }) + '\n');
      }
    });
  });
  return new Promise((res) => server.listen(0, '127.0.0.1', () => res({ server, seen, port: server.address().port })));
}

test('login, job push, accepted and rejected shares', async () => {
  const pool = await mockPool((m) => (m.params.nonce === 'aaaaaaaa'
    ? { id: m.id, jsonrpc: '2.0', error: null, result: { status: 'OK' } }
    : { id: m.id, jsonrpc: '2.0', error: { code: -1, message: 'Low difficulty share' } }));
  const c = new StratumClient({ host: '127.0.0.1', port: pool.port, login: 'WALLET+500', pass: 'x', keepaliveMs: 100000 });
  const jobs = [];
  c.on('job', (j) => jobs.push(j));
  await c.connect();
  await new Promise((r) => setTimeout(r, 150));
  assert.equal(jobs.length, 2);
  assert.equal(jobs[0].jobId, 'j1');
  assert.equal(jobs[1].target, '0100000000000000');
  const login = pool.seen[0];
  assert.equal(login.params.login, 'WALLET+500');
  assert.deepEqual(login.params.algo, ['rx/0']);
  assert.equal(await c.submit('j1', 'aaaaaaaa', 'cd'.repeat(32)), true);
  assert.equal(await c.submit('j1', 'bbbbbbbb', 'cd'.repeat(32)), false);
  const sub = pool.seen.find((m) => m.method === 'submit');
  assert.deepEqual(sub.params, { id: 'sess1', job_id: 'j1', nonce: 'aaaaaaaa', result: 'cd'.repeat(32) });
  c.close(); pool.server.close();
});
