// Hartii Labs RandomX miner - worker thread: cache/dataset building and the hashing loop.
import { parentPort, workerData } from 'node:worker_threads';
import { fillCache, makeCache, fillDatasetRange, RandomXVM } from '../engine/randomx.mjs';
import { hexToBytes, bytesToHex, setNonce, meetsTarget, nonceHex } from '../net/protocol.mjs';

const { cacheSab, datasetSab, threadIndex } = workerData;
const cacheMem = new Int32Array(cacheSab);
const dataset = datasetSab ? new Int32Array(datasetSab) : null;
let cache = null, vm = null, job = null, generation = 0, hashed = 0, lastReport = Date.now();

function report(force) {
  const now = Date.now();
  if (force || now - lastReport >= 1000) { parentPort.postMessage({ type: 'hashes', n: hashed, ms: now - lastReport }); hashed = 0; lastReport = now; }
}

async function mine() {
  const my = ++generation;
  while (my === generation && job && vm) {
    const j = job;
    for (let i = 0; i < 2 && my === generation; i++) {
      setNonce(j.blob, j.nonce);
      const h = vm.hash(j.blob);
      hashed++;
      if (meetsTarget(h, j.target)) parentPort.postMessage({ type: 'share', jobId: j.jobId, nonce: nonceHex(j.nonce), result: bytesToHex(h) });
      j.nonce = (j.nonce + j.step) >>> 0;
    }
    report(false);
    await new Promise((r) => setImmediate(r)); // let new messages (jobs, stop) in
  }
}

parentPort.on('message', (m) => {
  switch (m.type) {
    case 'cache': { // thread 0 only: Argon2d fill
      const key = hexToBytes(m.keyHex);
      fillCache(key, cacheMem);
      parentPort.postMessage({ type: 'cacheDone', ms: 0 });
      break;
    }
    case 'programs': { // every thread: build the superscalar programs for the key (cheap)
      generation++; job = null; vm = null;
      cache = makeCache(hexToBytes(m.keyHex), cacheMem);
      parentPort.postMessage({ type: 'programsDone' });
      break;
    }
    case 'fill': {
      const step = 65536;
      for (let s = m.start; s < m.end; s += step) {
        fillDatasetRange(cache, dataset, s, Math.min(m.end, s + step));
        parentPort.postMessage({ type: 'fillProgress', items: Math.min(m.end, s + step) - s });
      }
      parentPort.postMessage({ type: 'filled' });
      break;
    }
    case 'ready': {
      vm = new RandomXVM(dataset && m.full ? { dataset } : { cache });
      parentPort.postMessage({ type: 'readyDone' });
      break;
    }
    case 'job': {
      job = { jobId: m.jobId, blob: hexToBytes(m.blobHex), target: m.target, nonce: m.nonceStart >>> 0, step: m.step };
      if (vm) mine();
      break;
    }
    case 'stop': generation++; job = null; report(true); break;
    case 'exit': process.exit(0);
  }
});
