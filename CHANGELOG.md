# Changelog

## 1.4.0 (2026-12-18) — Worker/Stratum Hardening, Coalesced Event Loop, CLI Strictness & Status API Fixes
- **Miner engine & lifecycle (`src/miner.rs`):**
  - Hoisted `blob2` buffer allocation out of the `worker_loop2` hot loop, updating it via `clone_from` only when job generation changes (`g != seen_gen`).
  - Added an `abort: Arc<AtomicBool>` signal checked inside both `spawn_workers` ready-wait loops; on thread-spawn failure, `abort` is set, spawned workers are joined, and `seed` is cleared before returning `Err`.
  - Implemented `Drop for Miner` calling `stop_workers()` to guarantee clean worker thread teardown on early exit or unwind.
  - Added `Miner::worker_count(&self) -> usize` tracking live started workers and clamped `Miner::set_active()` to `live_workers`.
- **AES engine (`src/aes.rs`):**
  - Removed unused `k01`/`k23` round-key setup in `fill1r_vaes`.
  - Bounded `_mm_prefetch` 512-byte lookahead strictly inside the input slice (`pf_limit`) in both `hash1r_vaes` and `hash1r` so prefetch pointers never advance past `end`.
- **Stratum client (`src/stratum.rs`):**
  - Validated JSON-RPC `id` values are finite, non-negative integers `<= 2^53` via `parse_rpc_id` (used for both login and reader replies).
  - Required `result` to be a JSON object (`J::Obj`) when `error` is null so malformed `result: null`, missing `result`, or non-object replies never count as accepted shares.
  - Surfaced sanitized non-OK `status` strings (and malformed reply reasons) as the error message when `error` is null, and rejected non-string `status` values.
  - Required a non-empty string `id` on Stratum login responses and implemented `Drop for Stratum` calling `self.close()`.
  - Simplified `poll_line` to a single `fill_buf()` call per loop iteration with `saturating_add` length checks.
- **Event loop, CLI & tuner (`src/main.rs`):**
  - Drained all queued `ev_rx` events per loop iteration before `rpc.check_timeouts()`, coalescing consecutive `Event::Job` messages so only the latest job is applied (while still recording RX timestamps for every received event).
  - Reset `last_status` and `last_hashes` (and the HTTP rate window) on login and after seed changes, and skipped `gov.update(hr)` when the elapsed window `dt < 5.0` s.
  - Reported `m.worker_count()` in `live_status.threads` and capped `gov.max` (and `gov.active`) to `m.worker_count()`.
  - Added `parse_pool_addr` to strip `[`/`]` around bracketed IPv6 hosts and reject unbracketed ambiguous colons, empty hosts, and port `0`.
  - Added `BOOL_FLAGS`/`VALUE_FLAGS` whitelists in `Args::parse`, returning an error (exit code `2`) on unknown `--*` flags or missing flag values.
  - Restricted `cmd_tune` to `jit` or `threads` (exit code `2` otherwise), honored `--no-pin` in `tune threads`, and skipped writing `hartii-rx.tune` when `best.2 <= 0.0`.
- **HTTP status server (`src/status.rs`):**
  - Reused the cloned `Option<Arc<Shared>>` snapshot inside `LiveStatus::snapshot` to avoid reacquiring `miner_shared` while holding `rate_window`.
  - Added a 2 s `write_timeout`, accepted `?query` strings on `/status`, `/api/status`, and `/`, and removed unused duplicate `status::spawn`.
- **Tests & docs (`src/stratum.rs`, `src/main.rs`, `Cargo.toml`, `README.md`, `CHANGELOG.md`):**
  - Added unit tests for malformed Stratum `result: null` / missing / non-object / sanitized non-OK `status` replies and `id` bounds, empty login session `id` rejection, `Args::parse` unknown-flag and missing-value rejection, and IPv4/hostname/IPv6 pool address splitting.
  - Bumped crate version to `1.4.0` (measured benchmarks in `README.md` remain labeled at the version on which they were measured; no new benchmark numbers claimed).

## 1.3.0 (2026-12-18) — Stratum Hardening, Dataset Memory Reuse, L3-Aware Threading & Built-In CI Vector/JIT Suite
- **Stratum reliability, timeouts & hostile-input bounds (`src/stratum.rs`, `src/json.rs`, `src/main.rs`, `src/miner.rs`):**
  - Added explicit TCP connect (10 s), login handshake (15 s), socket write (10 s), reader tick (2 s), unanswered submit/keepalive RPC reply (30 s), and pool idle silence (90 s) timeouts so silent or half-open pools trigger clean reconnects instead of hanging login or swallowing shares.
  - Added a chunk-safe 64 KiB (`MAX_LINE_BYTES`) line-length cap in Stratum login and reader loops and a 32-level (`MAX_DEPTH`) recursion cap in `json::parse` to prevent OOM and thread stack-overflow aborts on hostile plain-TCP input.
  - Added `session_gen` generation IDs to `Job` and `Share` and paused workers via `Miner::clear_job()` whenever disconnected, preventing old-session stale shares from being submitted under reused `job_id`s after reconnects and avoiding wasted CPU hashing during pool outages.
  - Reset exponential reconnect backoff (2 s to 60 s) only after a session proves stable (`>= 30 s` with a valid job or confirmed share/keepalive RPC reply) so instant-disconnect pools are not hammered every 2 s, and sliced backoff sleeps to honor `--minutes`.
  - Sanitized untrusted pool strings (`json::sanitize_terminal`) before printing to terminal logs, validated job blob bounds (`>= 43` bytes, non-zero 32-bit/64-bit targets, non-empty `seed_hash`), fixed login `agent` version reporting (`hartii-rx/1.3.0`), and tightened CLI flag/subcommand validation.
- **Live `/status` atomics, accurate `large_pages` & clean VM fallback (`src/status.rs`, `src/mem.rs`, `src/miner.rs`):**
  - Upgraded `/status` (`LiveStatus`) to serve live atomic counters (`uptime_sec`, `connected`, `total_hashes`, `active_workers`, `hashrate`, `accepted`, `rejected`, `reconnects`, `height`, `difficulty`, `large_pages`) without freezing while the main thread builds datasets or sleeps in backoff.
  - Wired `Miner::large_pages()` into `/status` (fixing hardcoded `false`) and fixed Linux Transparent Huge Pages reporting in `src/mem.rs` to check `/sys/kernel/mm/transparent_hugepage/enabled` (`[always]`/`[madvise]` vs `[never]`) and verify faulted-in `AnonHugePages` in `/proc/self/smaps`.
  - Added automatic `ways=2 -> ways=1` single-scratchpad VM fallback when 2-way worker initialization fails, dense worker rank assignment on partial startup, and a clean non-zero error exit if zero worker VMs can start.
- **Dataset memory reuse, L3-aware thread sizing & W^X hardening (`src/miner.rs`, `src/mem.rs`, `src/main.rs`, `src/jit.rs`, `src/vm.rs`, `src/dataset.rs`):**
  - Reused the allocated 2.18 GiB `Dataset` `Region` in place across RandomX seed-hash changes instead of freeing and reallocating, preventing silent degradation from 2 MiB huge pages to 4 KiB pages over days of uptime, and built datasets across all logical CPUs by default.
  - Added OS L3 cache discovery (`GetLogicalProcessorInformationEx(RelationCache)` on Windows, deduplicated sysfs `cache/index*` on Linux) so `--threads auto` and `hartii-rx tune threads` respect the RandomX 2 MiB L3 cache per thread rule.
  - Added a multi-thread W^X vs `--rwx` contention A/B benchmark in `hartii-rx tune jit` to measure cross-core `VirtualProtect`/`mprotect` and TLB shootdown overhead at full worker thread count.
  - Tightened `ItemJit` (`CodeBuf`) from permanent `RWX` to write-once `RW -> RX` (`W^X`), checked protection-flip return codes, split `vm::decode_raw` from `vm::decode` so the reference interpreter oracle is independent of compiler passes, and removed raw-pointer aliasing/provenance hazards in `Vm::hash`, `Vm2::hash2`, and `Dataset::build`.
- **Built-in `cargo test` CI coverage & docs (`src/*.rs`, `Cargo.toml`, `README.md`):**
  - Wired 35 unit and sparse-dataset JIT tests directly into `cargo test` (~5 s runtime on Windows and Linux CI): official `tevador/RandomX` vectors (`a`–`c` + `1f` `ISUB_R` 31-byte key edge case in light & full x86-64 JIT + `Vm2`), `AesGenerator1R`, 10 `SuperscalarHash` generator hashes, Argon2d cache words & AVX2/scalar parity, Win64/SysV JIT-vs-`decode_raw` differential parity across all 4 rounding modes, MXCSR preservation, JSON/Stratum bounds, and version/docs drift fences.
  - Declared `rust-version = "1.89"` MSRV in `Cargo.toml`, documented Windows `+stable-x86_64-pc-windows-gnu` builds, GitHub Release binaries, and Windows/Linux 2 MiB huge-page setup in `README.md`, and corrected 1.2.0's early-prefetch frequency description to measured values (~14% of programs, mean ~12 instructions ahead of loop tail).
- **Ideas not done:** dual-mapped RW+RX shared-section JIT buffer (`CreateFileMappingW` / `memfd_create`) to eliminate W^X flips without `--rwx`, fused `hashAndFillAes1Rx4` single-pass scratchpad hash+fill across consecutive nonces, next-iteration scratchpad prefetch in JIT loop tail, Windows >64-CPU multi-processor-group & per-NUMA-node dataset allocation, and native TLS Stratum without external crates.

## 1.2.0 (2026-12-16) — Self-Modifying JIT Compiler Passes, Full 256-Bit VAES 1R/4R & Linux HugePages
- **x86-64 JIT compiler optimizations (`src/vm.rs`, `src/jit.rs`):**
  - **Dead-`CFROUND` Elimination:** statically eliminates redundant `ldmxcsr` pipeline-serializing stalls when followed by another unconditional `CFROUND` prior to any rounding-sensitive FP instruction.
  - **Speculative Early DRAM Prefetch:** schedules next-iteration dataset cache-line prefetch after the final `Cbranch` / write to `readReg2`/`readReg3` (fires in ~14% of programs, mean ~12 instructions ahead of the loop tail).
  - **Self-Modifying Baked 64-Bit Dataset Immediate:** patches `dataset_base + dataset_offset` directly as a 64-bit immediate into the JIT machine code (`patch_ds` / `patch_pair_ds`), eliminating 16,384 context memory loads per hash.
  - **Software-Pipelined `SuperscalarHash` (`build_item_jit`):** prefetches L1 cache line for `item + 2` at loop entry (~6.4 s full 2.18 GiB dataset build on i7-1255U).
- **256-bit VAES (`AVX2`) `AesGenerator4R` (`src/aes.rs`):** upgraded `fill_aes_4rx4` (17.4 KiB bytecode generation per hash) to dual-lane YMM VAES, halving AES round instruction count with bit-exact SSE parity test.
- **Linux 2 MiB Huge Pages & Hybrid P/E-Core Topology (`src/mem.rs`):** added `MAP_HUGETLB` + unprivileged 2 MiB-aligned `MADV_HUGEPAGE` THP allocation, `/sys/devices/system/cpu` `core_id` + `cpu_capacity` hybrid P-core sorting, `sched_setaffinity`, and `nice`.
- Verified bit-for-bit across official `tevador/RandomX` vectors (`a`–`e`), 3,000 dataset items, 150 interleaved pairs, and differential JIT fuzz runs (`0` mismatches).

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
