// Hartii Labs RandomX miner - XMRig-style JSON-RPC stratum client over TCP (Node).
import net from 'node:net';
import tls from 'node:tls';
import { EventEmitter } from 'node:events';

/**
 * Events: 'job' (job), 'accepted' (info), 'rejected' (info), 'connected', 'disconnected', 'error', 'log' (string).
 * job = { jobId, blob, target, seedHash, height, algo }
 */
export class StratumClient extends EventEmitter {
  constructor({ host, port, login, pass = 'x', agent = 'hartii-randomx/0.1.0', useTls = false, keepaliveMs = 30000 }) {
    super();
    Object.assign(this, { host, port, login, pass, agent, useTls, keepaliveMs });
    this.nextId = 1;
    this.pending = new Map();
    this.sessionId = null;
    this.sock = null;
    this.buf = '';
    this.timer = null;
    this.closed = false;
  }

  connect() {
    return new Promise((resolve, reject) => {
      let settled = false;
      const onConnect = () => {
        this.emit('connected');
        this.#send('login', { login: this.login, pass: this.pass, agent: this.agent, algo: ['rx/0'] }).then((res) => {
          this.sessionId = res.id;
          if (res.job) this.#onJob(res.job);
          this.timer = setInterval(() => this.#keepalive(), this.keepaliveMs);
          this.timer.unref?.();
          settled = true; resolve(res);
        }).catch((e) => { settled = true; reject(e); this.close(); });
      };
      const opts = { host: this.host, port: this.port };
      this.sock = this.useTls ? tls.connect(opts, onConnect) : net.connect(opts, onConnect);
      this.sock.setEncoding('utf8');
      this.sock.setNoDelay(true);
      this.sock.on('data', (d) => this.#onData(d));
      this.sock.on('error', (e) => { this.emit('error', e); if (!settled) { settled = true; reject(e); } });
      this.sock.on('close', () => {
        clearInterval(this.timer);
        for (const p of this.pending.values()) p.reject(new Error('connection closed'));
        this.pending.clear();
        this.emit('disconnected');
      });
    });
  }

  close() { this.closed = true; clearInterval(this.timer); this.sock?.destroy(); }

  #onData(chunk) {
    this.buf += chunk;
    let i;
    while ((i = this.buf.indexOf('\n')) >= 0) {
      const line = this.buf.slice(0, i).trim();
      this.buf = this.buf.slice(i + 1);
      if (!line) continue;
      let msg;
      try { msg = JSON.parse(line); } catch { this.emit('log', 'bad json from pool: ' + line.slice(0, 80)); continue; }
      this.#onMessage(msg);
    }
  }

  #onMessage(msg) {
    if (msg.method === 'job' && msg.params) { this.#onJob(msg.params); return; }
    if (msg.id != null && this.pending.has(msg.id)) {
      const p = this.pending.get(msg.id);
      this.pending.delete(msg.id);
      if (msg.error) p.reject(Object.assign(new Error(msg.error.message || 'pool error'), { code: msg.error.code }));
      else p.resolve(msg.result);
    }
  }

  #onJob(j) {
    if (!j.blob || !j.job_id || !j.target) return;
    this.emit('job', { jobId: j.job_id, blob: j.blob, target: j.target, seedHash: j.seed_hash, height: j.height, algo: j.algo });
  }

  #send(method, params) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.sock.write(JSON.stringify({ id, jsonrpc: '2.0', method, params }) + '\n');
    });
  }

  #keepalive() { if (this.sessionId) this.#send('keepalived', { id: this.sessionId }).catch(() => {}); }

  /** Submit a share. Resolves true when the pool accepts it. */
  async submit(jobId, nonceHexStr, resultHex) {
    try {
      const res = await this.#send('submit', { id: this.sessionId, job_id: jobId, nonce: nonceHexStr, result: resultHex });
      const ok = !res || res.status === 'OK' || res.status === undefined;
      this.emit(ok ? 'accepted' : 'rejected', { jobId, nonce: nonceHexStr, res });
      return ok;
    } catch (e) {
      this.emit('rejected', { jobId, nonce: nonceHexStr, error: e.message });
      return false;
    }
  }
}
