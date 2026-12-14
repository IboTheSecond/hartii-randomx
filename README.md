# hartii-randomx

Hartii Labs' own Monero (RandomX, `rx/0`) CPU miner. Pure JavaScript, zero dependencies, MIT licensed.
Written from the public RandomX specification (tevador/RandomX v1.2.1); no third-party miner code or binaries are used or shipped.

Version 0.1.0. Runs on Node 20+ (developed on Node 24, Windows 11).

## What is in it

| Part | File |
|---|---|
| Argon2d cache fill (256 MiB), BLAKE2b | `src/engine/argon2.mjs`, `blake2b.mjs` |
| SuperscalarHash generator + dataset items | `src/engine/superscalar.mjs` |
| RandomX VM (program decode, interpreter, scratchpad, AES generators, final hash) | `src/engine/vm.mjs`, `aes.mjs` |
| 64-bit integer math on 32-bit pairs, directed float rounding (all four modes) | `src/engine/math64.mjs`, `fpu.mjs` |
| Stratum client (XMRig style JSON-RPC), target and nonce helpers | `src/net/stratum.mjs`, `protocol.mjs` |
| Worker-thread miner (shared 2 GiB dataset), session glue | `src/node/miner.mjs`, `worker.mjs`, `session.mjs` |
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
node src/cli.mjs test                          # official vectors (about 1-2 minutes)
node src/cli.mjs bench [--full] [--threads N]  # measure; --full builds the 2 GiB dataset
node src/cli.mjs mine --pool host:port --wallet <monero address> [--threads N] [--minutes M] [--diff D] [--light] [--tls]
```

- Default threads = logical cores minus 2, so the laptop stays usable.
- `mine` needs your own Monero address; it refuses to start without one and never invents one.
- `--diff D` appends `+D` to the login (nodejs-pool software syntax: fixed difficulty). Pools clamp it to their minimum.
- `--light` uses only the 256 MiB cache (very slow, only for tiny machines). Default is full mode: a 2.18 GB dataset shared by all threads, built once per seed.
- The dataset is rebuilt automatically when the pool's `seed_hash` changes (about every 2.8 days).
- Full mode needs about 2.6 GB of free RAM. Close heavy apps first.

## Measured numbers (honest)

Machine: i7-1255U (2 performance + 8 efficiency cores, 12 threads), 15.7 GiB RAM (about 2 GiB free at the time), Windows 11, Node 24.15. Another CPU-heavy node process (an unrelated miner of the owner's) was running during every measurement, so these are loaded-machine numbers; an idle machine will be somewhat better.

| What | Result |
|---|---|
| Argon2d cache fill, 1 thread | 18 to 48 s (varies with load) |
| Dataset item (after JIT warm-up) | 55 to 105 microseconds per item per thread |
| Full dataset build (34,078,718 items, 10 threads) | about 25 minutes on the loaded laptop (the ideal figure from the item rate is 6 to 10 minutes). Done once per seed, the seed changes about every 2.8 days |
| JIT warm-up | about 30 s before dataset threads reach full speed; the hashing loop needs about 1 minute |
| Light mode (cache only), 1 thread | 0.1 to 0.4 H/s (unusable for mining) |
| **Full mode, 10 threads, steady state** | **about 12 H/s** (11.9 H/s average over a 60 s window, range 10.5 to 13.3) |

For comparison, a native RandomX miner gets several hundred H/s on this chip. A JavaScript interpreter of a JIT-oriented algorithm is simply much slower: expect roughly 20x to 40x less. The honest summary is that this miner is correct and works, and is slow.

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
