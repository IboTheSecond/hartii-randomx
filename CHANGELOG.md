# Changelog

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
