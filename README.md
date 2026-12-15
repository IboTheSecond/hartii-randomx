# hartii-randomx

Hartii Labs' own Monero (RandomX, `rx/0`) CPU miner. JavaScript plus hand-assembled WebAssembly, zero dependencies, MIT licensed.
Written from the public RandomX specification (tevador/RandomX v1.2.1); no third-party miner code or binaries are used or shipped.

Version 0.2.0. Runs on Node 20+ (developed on Node 24, Windows 11).

## Engines (0.2.0)

Two engines, same results (both pass the official vectors):

- `wasm` (default): the hot paths are WebAssembly modules written in this repo by a tiny binary assembler (`src/wasm/asm.mjs`; no wat2wasm, no emscripten). BLAKE2b, AES generators/hash, Argon2d, SuperscalarHash (compiled per seed, i64 locals) and the RandomX VM. The VM is a bytecode interpreter in WASM with native i64 and SIMD f64x2 registers; directed rounding (all four modes) is branch-free SIMD with a guarded scalar fallback, bit-identical to the exact reference. Cache, dataset and per-thread scratchpads live in one shared `WebAssembly.Memory`. At startup the miner runs a self-check against the official vectors (about 4 s) and falls back to the JS engine if it fails or if SIMD/shared memory is missing.
- `js`: the original pure JavaScript engine (`--engine js`), kept as the readable reference and as fallback.

An experimental per-program WASM JIT (`--wasm-vm jit`, `src/wasm/jit.mjs`) is included. It is correct (tested against the BigInt reference) but slower here, because V8's baseline compiler costs about as much per program as running it. It is not the default.

## What is in it

| Part | File |
|---|---|
| Argon2d cache fill (256 MiB), BLAKE2b | `src/engine/argon2.mjs`, `blake2b.mjs` |
| SuperscalarHash generator + dataset items | `src/engine/superscalar.mjs` |
| RandomX VM (program decode, interpreter, scratchpad, AES generators, final hash) | `src/engine/vm.mjs`, `aes.mjs` |
| 64-bit integer math on 32-bit pairs, directed float rounding (all four modes) | `src/engine/math64.mjs`, `fpu.mjs` |
| Stratum client (XMRig style JSON-RPC), target and nonce helpers | `src/net/stratum.mjs`, `protocol.mjs` |
| Worker-thread miner (shared 2 GiB dataset), session glue | `src/node/miner.mjs`, `worker.mjs`, `session.mjs` |
| WASM runtime (assembler, BLAKE2b, AES, FPU, Argon2d, SuperscalarHash, VM, optional JIT) | `src/wasm/*.mjs` |
| CLI | `src/cli.mjs` |

The engine (`src/engine`, `src/net/protocol.mjs`) uses no Node-only APIs and can be reused in a browser. Only `src/node` and `src/net/stratum.mjs` need Node.

## Correctness

Mining was only enabled after the official vectors passed. `node src/cli.mjs test` checks, from tevador's `tests.cpp`:

- Argon2d cache words for key `test key 000` (3 positions of 33.5 million)
- 4 dataset items (first 64-bit word)
- all 5 end-to-end hash vectors (a to e, two different keys)

`npm test` (`node --test test/`) adds: BLAKE2b against Node's crypto, 64-bit multiplies against BigInt (edge words), reciprocal vectors, AesGenerator1R vector, directed-rounding float ops against an exact BigInt implementation (including overflow), a differential test of the fast interpreter against a slow literal BigInt reference VM in all four rounding modes, stratum client against a mock pool, and an end-to-end test where a mock pool independently re-hashes every submitted share.

Two real bugs were found by that method during development and are covered by regression tests: a missing carry when stepping a double by one ulp (broke directed rounding), and an overflow-to-infinity rule for the round-down and round-toward-zero modes.

## Usage

```
node src/cli.mjs test [--engine js|wasm] [--full]   # official vectors (wasm about 30 s; --full also builds the dataset and re-checks worker shares)
node src/cli.mjs bench [--engine js|wasm] [--full] [--threads N] [--solo]  # measure; --full builds the 2 GiB dataset
node src/cli.mjs mine --pool host:port --wallet <monero address> [--threads N] [--minutes M] [--diff D] [--light] [--tls]
```

- Default threads = logical cores minus 2, so the laptop stays usable.
- `mine` needs your own Monero address; it refuses to start without one and never invents one.
- `--diff D` appends `+D` to the login (nodejs-pool software syntax: fixed difficulty). Pools clamp it to their minimum.
- `--light` uses only the 256 MiB cache (very slow, only for tiny machines). Default is full mode: a 2.18 GB dataset shared by all threads, built once per seed.
- The dataset is rebuilt automatically when the pool's `seed_hash` changes (about every 2.8 days).
- Full mode needs about 2.6 GB of free RAM. Close heavy apps first.

## Measured numbers (honest)

Machine: i7-1255U (2 performance + 8 efficiency cores, 12 threads), 15.7 GiB RAM, Windows 11, Node 24.15. The laptop was shared with the owner's other CPU-heavy processes (40 to 70 percent load) during every measurement, so these are loaded-machine numbers; run-to-run spread is large (the 10-thread figure rose to about 115 H/s when the load dropped). Both columns measured the same day on the same machine, except the 0.1.0 full-mode rate, which is the 0.1.0 README figure.

| What | 0.1.0 (js engine) | 0.2.0 (wasm engine) |
|---|---|---|
| Argon2d cache fill, 1 thread | 10.8 to 18 s | 2.7 s |
| SuperscalarHash dataset item | 129 us | 7.7 us |
| Full dataset build, 10 threads | about 25 min measured; 440 s ideal | 26 to 37 s |
| Light mode hash (cache only), 1 thread | 0.31 H/s | 4.3 H/s |
| Full mode, 1 thread alone | not measured | 8.7 to 11.6 H/s |
| **Full mode, 10 threads, 60 s average** | **about 12 H/s** | **63 and 80 H/s (two runs), 115 H/s at low load** |

Per hash (1 thread): VM programs about 60 ms, AES scratchpad fill and hash about 7 ms, BLAKE2b under 0.1 ms.

How close to XMRig: no public XMRig figure for the i7-1255U was found (the closest published number is a desktop i7-12700 at 5.26 kH/s, https://pool.kryptex.com/device/cpu/Intel/i7-12700, retrieved 2026-12-15); the owner's estimate for this laptop is 2 to 3 kH/s (unverified, run `xmrig --bench=1M` to get it). Against that estimate this miner is about 3 to 5 percent of XMRig, not parity.

What limits it: the VM is an interpreter, and a WASM interpreter has one indirect dispatch jump per RandomX instruction. On random programs that jump is mispredicted almost every time: measured 3 ns per instruction when the instruction repeats, 14 ns on random mixes on a P-core, 30 to 48 ns on an E-core. Eight of the ten mining threads here run on E-cores. Native miners generate straight-line machine code and have none of this. A per-program WASM JIT removes the dispatch but V8 has to compile every program (8 per hash, all different); measured Liftoff compile cost was about as large as the execution itself, and TurboFan about 10x more. Pure JS/WASM realistically lands at roughly 10 to 25 percent of native; the remaining levers are listed in CHANGELOG.md.

## Expected time per share and earnings

Shares: expected seconds per share = pool difficulty / hashrate. At 12 H/s:

| Pool difficulty | Expected time per share |
|---|---|
| 500 | about 42 s |
| 1000 (default on port 3333 of nodejs-pool style pools, "low-end hardware") | about 83 s |
| 5000 | about 7 minutes |

Shares are random (exponential), so single gaps vary a lot. A first accepted share within 5 minutes at diff 1000 is about 97 percent likely at 12 H/s.

Earnings: the reward share is hashrate / network hashrate. Assuming a network around 5 GH/s (check the current figure, it moves), 12 H/s is about 2.4e-9 of the network: roughly 1e-6 XMR per day, about 0.0003 USD per day at a few hundred USD per XMR. Pools pay out above a minimum (SupportXMR 0.1 XMR by default as far as the pool software defaults go; check the pool), which would take centuries at this rate. This is a learning and proof-of-work project, not an income source. Mining also costs electricity: all 10 threads busy draws maybe 20 to 30 W on this laptop.

## Pools

Reachable at the time of writing (plain TCP connect test only, no login): `pool.supportxmr.com:3333`, `gulf.moneroocean.stream:10001`, `pool.hashvault.pro:3333`.
Fixed difficulty: the pool software SupportXMR and MoneroOcean are built on (nodejs-pool) takes `address+difficulty` as the login (`--diff 1000`), clamped to the pool's min and max. Its stock port 3333 starts at difficulty 1000. Not verified live against a real pool in this build: no wallet address was available, so no real share has been submitted yet. What is verified is the same protocol against a mock pool that independently re-hashes every share (`test/e2e.test.mjs`).

Pool stats for SupportXMR: `https://supportxmr.com/api/miner/<address>/stats`; the dashboard at `https://www.supportxmr.com/#/dashboard` takes the address.

## Limits and notes

- Plain TCP stratum plus `--tls`; no automatic reconnect (the miner exits when the pool drops, wrap it in a loop if you want persistence).
- The nonce space is split evenly between threads; the pool's extra-nonce scheme (NiceHash style) is not implemented.
- Dataset build competes with everything else for CPU; the miner does not lower its priority. Use `--threads` to leave more headroom.
- `bench --skip-fill` leaves the dataset unfilled to time hashing without the 25 minute build; its hashes are not valid.
- Not hardened for hostile pools (it trusts job fields as given); do not use with an untrusted pool.

## License

MIT, Hartii Labs.
