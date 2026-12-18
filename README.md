# hartii-rx (hartii-randomx v1.4.0)

Pure-Rust Monero (RandomX `rx/0`) CPU miner with a hand-written self-modifying x86-64 JIT compiler, 256-bit VAES (AVX2) 1R/4R dual-lane AES engines, Windows + Linux 2 MiB Huge Pages with in-place 2.18 GiB dataset reuse across seed changes, L3-cache-aware hybrid P/E-core thread pinning, resilient Stratum networking, and a live localhost HTTP JSON status API.

**Zero JavaScript. Zero external dependencies (`std` only). MIT licensed.**
Written from the public RandomX v1.2.1 specification — no third-party miner code or binaries.

## Architecture

| Subsystem | Module | Notes |
|---|---|---|
| BLAKE2b | `src/blake2b.rs` | Pure Rust (RFC 7693 + Argon2 variable-length `H'`) |
| Argon2d (256 MiB cache) | `src/argon2.rs` | AVX2 BlaMka (~0.41 s single-thread) + scalar fallback |
| 256-bit VAES + AES-NI 1R/4R | `src/aes.rs` | Runtime-dispatched 256-bit YMM VAES dual-lane (`fill1r`, `fill4r`, `hash1r`) + 4x-unrolled L1-prefetched AES-NI fallback |
| SuperscalarHash + Dataset | `src/superscalar.rs`, `src/dataset.rs` | Write-once W^X (`RX`) JIT item builder with 2-item-ahead L1 prefetching; 2.18 GiB dataset reused in place across seed changes |
| Self-Modifying RandomX x86-64 JIT | `src/vm.rs`, `src/jit.rs`, `src/asm.rs` | Per-thread 64 KiB W^X code buffer (optional `--rwx`), baked 64-bit dataset immediate pointers, dead-`CFROUND` elimination, early DRAM prefetch when `rr[2]`/`rr[3]` and branches finish early (~14% of programs), 1-way & 2-way interleaved execution (with automatic `2 -> 1` fallback), pass-free `decode_raw` reference interpreter oracle |
| Huge Pages, L3 & Hybrid Topology | `src/mem.rs` | Windows `VirtualAlloc` (`MEM_LARGE_PAGES` + `SeLockMemoryPrivilege`) & `GetLogicalProcessorInformationEx` (P/E efficiency class + L3 cache size); Linux `MAP_HUGETLB` + sysfs/`/proc/self/smaps`-verified `MADV_HUGEPAGE` THP, sysfs L3 & `cpu_capacity` P-core sorting, `sched_setaffinity`, `nice` |
| Stratum Client | `src/stratum.rs`, `src/json.rs` | XMRig-compatible JSON-RPC over plain TCP; connect/login/read/write/RPC reply timeouts; 64 KiB line cap & 32-level JSON recursion cap; session-generation share filtering & worker pause on disconnect; terminal output sanitization; stable-session exponential backoff (2 s to 60 s) |
| Live HTTP Status API | `src/status.rs` | Localhost-only `127.0.0.1:<port>` `GET /status` & `GET /api/status` serving live atomic counters (uptime, hashrate, shares, connection state, verified `large_pages`) |
| Multi-thread Miner & Governor | `src/miner.rs` | Cache-line-aligned counters, dense nonce partitioning, 2 MiB L3-per-thread auto sizing, E-core contention governor |

## Download or Build

### Prebuilt Binaries

Prebuilt standalone executables (`hartii-rx-windows-x86_64.exe` and `hartii-rx-linux-x86_64`) are published on the repository's **GitHub Releases** page for tagged releases (`v*`).

### Build from Source

Requires **Rust 1.89+** on `x86_64` with AES-NI and SSE4.1 (Rust 1.89 stabilized the `vaes` target feature used for runtime-dispatched 256-bit VAES; AVX2 and VAES are detected automatically at runtime). Zero external crates are downloaded — builds completely offline:

```bash
# Linux (x86_64):
cargo build --release --offline

# Windows without Visual Studio Build Tools (self-contained GNU toolchain):
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo +stable-x86_64-pc-windows-gnu build --release --offline
```

> **Windows linker note:** `rustup` on Windows defaults to `msvc`, which fails without Visual Studio Build Tools (and in Git Bash, coreutils `/usr/bin/link` shadows `link.exe` with `link: extra operand`). Using `+stable-x86_64-pc-windows-gnu` links cleanly without MSVC.

Binary output: `target/release/hartii-rx` (`target/release/hartii-rx.exe` on Windows).

## Enabling 2 MiB Huge Pages

RandomX performs 16,384 random reads across a 2.18 GiB dataset per hash, so 2 MiB OS huge pages significantly reduce TLB misses. `hartii-rx` requests huge pages automatically and reuses the allocated 2.18 GiB region across seed changes so large pages do not degrade over uptime:

- **Windows:** Open `secpol.msc` -> *Local Policies* -> *User Rights Assignment* -> *Lock pages in memory*, add your Windows user account, then **sign out and sign back in** (or reboot). Confirm `dataset ready ... (large pages)` in the log and `"large_pages": true` on `/status`.
- **Linux:** Reserve explicit 2 MiB huge pages (`MAP_HUGETLB`) with `sudo sysctl -w vm.nr_hugepages=1168`, or ensure Transparent Huge Pages are set to `always` or `madvise` in `/sys/kernel/mm/transparent_hugepage/enabled` (verified after dataset build via `/proc/self/smaps` `AnonHugePages`).

## Usage

```bash
hartii-rx --version
hartii-rx test [--interp-only]                    # full official tevador/RandomX vector gate
hartii-rx diff [--cases 200] [--iters 24]         # 1-way & 2-way JIT vs pass-free interpreter oracle
hartii-rx bench [--full] [--threads N] [--per-core]
hartii-rx tune [jit|threads]                      # single-core + multi-thread W^X A/B, or L3-aware thread tuning
hartii-rx mine --pool host:port --wallet <monero-addr> [--threads auto|N] [--http-port 18088] [--diff D] [--minutes M] [--light] [--priority below] [--rwx]
```

Notes:
- `--pool host:port` speaks plain TCP Stratum (`--tls` is rejected explicitly; use a plain-TCP pool port or a local TLS tunnel such as `stunnel`).
- `--http-port 18088` binds `127.0.0.1:18088` only (avoiding `18081`, `monerod`'s default RPC port).
- `--threads auto` selects `min(physical_cores - reserve, L3_bytes / 2 MiB)` unless overridden by `hartii-rx.tune`.
- `--light` runs cache-only interpreter mode (~256 MiB RAM, much slower than full 2.18 GiB JIT mode; intended for low-RAM machines or testing).

## Verification

- `cargo test --release --offline` (on Windows GNU: `cargo +stable-x86_64-pc-windows-gnu test --release --offline`) — runs 39 built-in unit & integration tests in ~5 s on both Windows and Linux CI: official RandomX vectors (`a`–`c` + `1f` `ISUB_R` 31-byte key edge case through light interpreter, x86-64 `Vm` JIT, and 2-way `Vm2` JIT), `AesGenerator1R`, 10 `SuperscalarHash` generator program hashes, Argon2d cache words & AVX2/scalar parity, multi-program Win64/SysV JIT-vs-`decode_raw` differential checks across all 4 IEEE-754 rounding modes & MXCSR preservation, VAES-vs-SSE parity, W^X `CodeBuf` protection, JSON depth/fuzz bounds, Stratum timeouts/line-cap/session-gen/backoff/sanitization, live `/status`, L3 auto-thread sizing, dataset memory reuse, and VM fallback.
- `hartii-rx test` — builds full 2.18 GiB datasets and verifies all official `tevador/RandomX` vectors (`a`–`e` + `1f`, 3,000 dataset items JIT vs reference, 150 interleaved 2-way pairs).
- `hartii-rx diff --cases 200` — differential fuzzing of 1-way JIT (all 4 `Opts` variants) and 2-way interleaved `Vm2` against the pass-free `decode_raw` reference interpreter across all four IEEE-754 rounding modes (`0` mismatches).

## Performance Reference

Measured on an Intel i7-1255U laptop (2 P-cores + 8 E-cores, 12 MiB L3, Windows 11, 4 KiB pages):
- Legacy JS (v0.1.0): ~12 H/s
- Legacy WASM (v0.2.0): ~63–115 H/s
- **Pure Rust x86-64 JIT + 256-bit VAES (`hartii-rx` v1.3.0): ~978–990 H/s** (~0.41 s Argon2d cache fill; ~6.4 s full 2.18 GiB dataset build)

Hardware class reference (full mode; varies with RAM channels, OS 2 MiB huge pages, and power limits):

| CPU Class | Physical / Threads | L3 Cache | Typical Hashrate |
|---|---|---|---|
| Intel i7-1255U (laptop, 4 KiB pages, measured) | 10C (2P+8E) / 12T | 12 MiB | ~978–990 H/s |
| AMD Ryzen 7 7700X (desktop, community estimate) | 8C / 16T | 32 MiB | ~10.5 kH/s |
| AMD Ryzen 9 7950X (desktop, community estimate) | 16C / 32T | 64 MiB | ~21.0 kH/s |

Pair with `hartii-kawpow` via `hartii-hub` to run GPU and CPU mining workloads side-by-side with unified localhost status monitoring.

## License

MIT
