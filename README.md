# hartii-rx (hartii-randomx v1.2.0)

Pure-Rust Monero (RandomX `rx/0`) CPU miner with a hand-written self-modifying x86-64 JIT compiler, speculative early DRAM prefetch scheduling, dead-`CFROUND` elimination, 256-bit VAES (AVX2) 1R/4R dual-lane AES engines, Windows + Linux 2 MiB Huge Pages & hybrid P/E-core affinity pinning, automatic pool reconnect, and a localhost HTTP JSON status API.

**Zero JavaScript. Zero external dependencies (`std` only). MIT licensed.**
Written from the public RandomX v1.2.1 specification — no third-party miner code or binaries.

## Architecture

| Subsystem | Module | Notes |
|---|---|---|
| BLAKE2b | `src/blake2b.rs` | Pure Rust |
| Argon2d (256 MiB cache) | `src/argon2.rs` | AVX2 BlaMka (~0.41 s single-thread) |
| 256-bit VAES + AES-NI 1R/4R | `src/aes.rs` | Runtime-dispatched 256-bit YMM VAES dual-lane (`fill1r`, `fill4r`, `hash1r`) + 4x-unrolled L1-prefetched AES-NI fallback |
| SuperscalarHash + Dataset | `src/superscalar.rs`, `src/dataset.rs` | JIT-compiled x86-64 item builder with 2-item-ahead L1 cache software pipelining |
| Self-Modifying RandomX x86-64 JIT | `src/vm.rs`, `src/jit.rs`, `src/asm.rs` | Self-patching 64 KiB W^X code buffer, baked 64-bit dataset immediate pointers (`0` L1D reload per iter), dead-`CFROUND` serializing-stall elimination, speculative early DRAM prefetch (~40–120 ops ahead of loop tail), 1-way & 2-way interleaved execution, reference interpreter oracle |
| Huge Pages & Hybrid Topology | `src/mem.rs` | Windows `VirtualAlloc` (`MEM_LARGE_PAGES` + `SeLockMemoryPrivilege`) & `GetLogicalProcessorInformationEx`; Linux `MAP_HUGETLB` + 2 MiB-aligned `MADV_HUGEPAGE` THP fallback, sysfs hybrid `cpu_capacity` P-core-first sorting, `sched_setaffinity`, `nice` |
| Stratum Client | `src/stratum.rs`, `src/json.rs` | XMRig-compatible JSON-RPC, keepalives, exponential-backoff auto-reconnect |
| HTTP Status API | `src/status.rs` | Localhost-only `127.0.0.1:<port>` `GET /status` JSON endpoint |
| Multi-thread Miner & Governor | `src/miner.rs` | Cache-line-aligned counters, nonce partitioning, E-core contention governor |

## Build

Requires Rust 1.75+ on x86-64 with AES-NI and SSE4.1 (AVX2 used automatically when available). No crates downloaded — builds completely offline:

```bash
cargo build --release --offline
# On Windows with MinGW GNU toolchain:
cargo +stable-x86_64-pc-windows-gnu build --release --offline
```

Binary output: `target/release/hartii-rx` (`target/release/hartii-rx.exe` on Windows).

## Usage

```bash
hartii-rx --version
hartii-rx test [--interp-only]                    # official RandomX vectors
hartii-rx diff --cases 200                        # JIT vs interpreter across all 4 rounding modes
hartii-rx bench [--full] [--threads N] [--per-core]
hartii-rx tune [jit|threads]
hartii-rx mine --pool host:port --wallet <monero-addr> [--threads auto|N] [--http-port 18081] [--diff D] [--minutes M] [--light] [--priority below]
```

## Verification

- `cargo test --release --offline` — BLAKE2b, JSON, Stratum target parsing, HTTP status JSON snapshot, miner governor.
- `hartii-rx test` — official tevador/RandomX vectors (reciprocals, Argon2d cache words, 3,000 dataset items JIT vs reference, end-to-end hashes `a`–`e`).
- `hartii-rx diff --cases 200` — differential fuzzing of the x86-64 JIT against the reference interpreter across all four IEEE-754 rounding modes (`0` mismatches).

## Performance & Example Output (approximate)

Intel i7-1255U laptop (2 P-cores + 8 E-cores, 12 threads, Windows 11):
- Legacy JS (v0.1.0): ~12 H/s
- Legacy WASM (v0.2.0): ~63–115 H/s
- **Pure Rust x86-64 JIT + 256-bit VAES (`hartii-rx` v1.2.0): ~978–990+ H/s** (~80x faster than JS; ~0.41 s cache fill; ~6.4 s full 2.18 GiB dataset)

Example desktop CPU reference (**gross before electricity**, unbenched vs XMRig on desktop CPUs — see [docs/BENCHMARK-VS-XMRIG.md](docs/BENCHMARK-VS-XMRIG.md); at `$0.12/kWh` residential power, net margin is typically negative):

| Example CPU | Est. Hashrate | Daily (approx.) | Weekly (approx.) | Monthly (approx.) |
|---|---|---|---|---|
| Intel i7-1255U (laptop) | ~1.0 kH/s | ~$0.024 | ~$0.16 | ~$0.71 |
| AMD Ryzen 7 7700X | ~10.5 kH/s | ~$0.25 | ~$1.73 | ~$7.40 |
| AMD Ryzen 9 7950X | ~21.0 kH/s | ~$0.49 | ~$3.45 | ~$14.80 |

Pair with `hartii-kawpow` via `hartii-hub` to mine Quai on your GPU and Monero on your CPU simultaneously on the same machine.

## License

MIT
