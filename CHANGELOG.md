# Changelog

## 1.2.0 (2026-12-16) — Self-Modifying JIT Compiler Passes, Full 256-Bit VAES 1R/4R & Linux HugePages
- **x86-64 JIT compiler optimizations (`src/vm.rs`, `src/jit.rs`):**
  - **Dead-`CFROUND` Elimination:** statically eliminates redundant `ldmxcsr` pipeline-serializing stalls when followed by another unconditional `CFROUND` prior to any rounding-sensitive FP instruction.
  - **Speculative Early DRAM Prefetch:** schedules next-iteration dataset cache-line prefetch immediately after the final `Cbranch` / write to `readReg2`/`readReg3` (~40–120 instructions ahead of the loop tail), adding ~35–45% DRAM latency-hiding lead time.
  - **Self-Modifying Baked 64-Bit Dataset Immediate:** patches `dataset_base + dataset_offset` directly as a 64-bit immediate into the JIT machine code (`patch_ds` / `patch_pair_ds`), eliminating 16,384 context memory loads per hash.
  - **Software-Pipelined `SuperscalarHash` (`build_item_jit`):** prefetches L1 cache line for `item + 2` at loop entry (~6.4 s full 2.18 GiB dataset build on i7-1255U).
- **256-bit VAES (`AVX2`) `AesGenerator4R` (`src/aes.rs`):** upgraded `fill_aes_4rx4` (17.4 KiB bytecode generation per hash) to dual-lane YMM VAES, halving AES round instruction count with bit-exact SSE parity test.
- **Linux 2 MiB Huge Pages & Hybrid P/E-Core Topology (`src/mem.rs`):** added `MAP_HUGETLB` + unprivileged 2 MiB-aligned `MADV_HUGEPAGE` THP allocation, `/sys/devices/system/cpu` `core_id` + `cpu_capacity` hybrid P-core sorting, `sched_setaffinity`, and `nice`.
- Verified bit-for-bit across all official `tevador/RandomX` vectors, 3,000 dataset items, 300 interleaved pairs, and 2,000 differential JIT fuzz runs (`500` programs × `4` IEEE-754 rounding modes, `0` mismatches).

## 1.0.0 (2026-12-15) — Pure Rust, Zero JavaScript
- Replaced the entire JavaScript/Node/WASM codebase with the standalone pure-Rust `hartii-rx` crate at the repository root (zero external crates, `std` only, MIT).
- Added automatic pool reconnect with exponential backoff (2s to 60s) keeping the 2.18 GiB RandomX dataset warm in RAM across pool drops.
- Added localhost-only (`127.0.0.1`) HTTP JSON status server (`--http-port PORT`, `GET /status` and `GET /api/status`) for `hartii-hub` and dashboards.
- Added cross-platform Linux x86-64 + Windows x86-64 JIT execution (`extern "win64"` ABI + Unix `mmap`/`mprotect`/`munmap`) and cross-OS GitHub Actions CI + release binary builds.
- Added live pool block `height` tracking in status lines, `--version`/`-V` flag, and `--no-governor` flag.

## 0.3.0-beta.1 (native engine preview)
- Rust std-only RandomX miner `hartii-rx` with an x86-64 JIT (per-thread patched-in-place code buffer, W^X flips), SuperscalarHash JIT, AES-NI, AVX2 Argon2d, stratum client (plain TCP), thread pinning (P cores first), governor, `tune`, `diff`, `bench`, `mine`.
- 978 to 990 H/s full mode on the i7-1255U (wasm 0.2.0: 63 to 115), dataset in 7 s, cache in 0.4 s. All official vectors and a 12000-program JIT-versus-interpreter differential pass.
- `--engine native` in the JS CLI (falls back to wasm if the binary is missing or `--tls` is used). New tests `test/native-diff.mjs`, `test/native-e2e.mjs`.
- Ideas not done: large-page measurement (needs "Lock pages in memory"), TLS, AVX-512 Argon2, paired A/B harness for the within-noise variants, per-core-type scratchpad placement.

## 0.2.0
- New WebAssembly engine (default, `--engine js|wasm`), hand-assembled from JS, no dependencies: BLAKE2b, AES, Argon2d, SuperscalarHash, RandomX VM interpreter with SIMD directed rounding. Startup self-check against official vectors with automatic fallback to the js engine.
- Full mode on this laptop: about 12 H/s to 63-115 H/s (10 threads, loaded machine); dataset build 25 min to about 30 s; cache fill 10-18 s to 2.7 s.
- Experimental per-program WASM JIT (`--wasm-vm jit`), not default (compile cost).
- New tests: wasm components against the JS engine, VM against the exact BigInt reference in all four rounding modes, official vectors through wasm, `test --full` for full-mode vectors and worker shares.
- e2e test uses difficulty 16 (the wasm miner outruns the slow JS verifier).

### Ideas not done
- Relaxed-SIMD FMA for the Dekker error terms (cuts directed mul/div/sqrt cost; needs a startup check that it really fuses).
- JIT with branch-free inline FP and an anomaly flag (no per-instruction ifs or calls, which are what make V8's baseline compiler slow), rerunning flagged hashes in the interpreter. Estimated 1.3x on P cores, more on E cores.
- SIMD Argon2d and a faster AES (bit-sliced or swizzle S-box).
- Pin threads to P cores / fewer E-core threads.
