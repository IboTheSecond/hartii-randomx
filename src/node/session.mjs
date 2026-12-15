// Hartii Labs RandomX miner - one mining session: pool connection + worker miner, glued together.
import { EventEmitter } from 'node:events';
import { Miner } from './miner.mjs';
import { StratumClient } from '../net/stratum.mjs';
import { parseTarget } from '../net/protocol.mjs';

/** Events: 'log' (string), 'accepted', 'rejected', 'job', 'disconnected'. */
export class MiningSession extends EventEmitter {
  constructor({ host, port, login, pass = 'hartii', useTls = false, threads, mode = 'full', engine, vm }) {
    super();
    this.miner = new Miner({ threads, mode, engine, vm });
    this.client = new StratumClient({ host, port, login, pass, useTls });
    this.accepted = 0; this.rejected = 0; this.height = 0; this.difficulty = 0; this.curJobId = null;
    this.stopped = false;
    this.inFlight = new Set();
    this.miner.on('status', (s) => this.emit('log', s));
    this.miner.on('error', (e) => this.emit('log', 'worker error: ' + e.message));
    this.miner.on('share', async (s) => {
      if (this.stopped || s.jobId !== this.curJobId) { if (!this.stopped) this.emit('log', 'stale share dropped'); return; }
      this.emit('log', `share found (nonce ${s.nonce}), submitting`);
      const p = this.client.submit(s.jobId, s.nonce, s.result);
      this.inFlight.add(p);
      try {
        const ok = await p;
        if (!this.stopped) { if (ok) this.accepted++; else this.rejected++; }
      } finally {
        this.inFlight.delete(p);
      }
    });
    this.client.on('accepted', (i) => this.emit('accepted', i));
    this.client.on('rejected', (i) => this.emit('rejected', i));
    this.client.on('error', (e) => this.emit('log', 'pool error: ' + e.message));
    this.client.on('disconnected', () => this.emit('disconnected'));
    this.client.on('job', async (j) => {
      this.curJobId = j.jobId; this.height = j.height; this.difficulty = parseTarget(j.target).difficulty;
      this.emit('job', j);
      await this.miner.setSeed(j.seedHash);
      if (this.curJobId === j.jobId) this.miner.setJob({ jobId: j.jobId, blob: j.blob, target: j.target });
    });
  }
  async start() { this.stopped = false; await this.client.connect(); }
  hashrate() { return this.miner.hashrate(); }
  async stop() {
    this.stopped = true;
    this.miner.stop();
    await this.miner.terminate();
    await Promise.allSettled([...this.inFlight]);
    this.client.close();
  }
}
