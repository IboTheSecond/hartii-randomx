# Changelog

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
