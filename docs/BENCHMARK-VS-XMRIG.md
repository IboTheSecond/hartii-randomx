# hartii-rx — Same-Machine Benchmark vs XMRig

`hartii-rx` (`v1.2.0`) is a zero-dependency pure-Rust RandomX x86-64 JIT miner. Until a side-by-side run on the **same machine, same thread count, and same Huge Pages state** is published against `XMRig`, treat `hartii-rx` as **beta** and prefer a user-installed `XMRig` binary for production CPU hashrate.

> **Do not micro-tune the JIT blind.** Measure against `XMRig` on the exact same box first.

## 1. Exact Comparison Protocol

Run both miners on the same machine, plugged into AC power, with background load stopped, identical thread count (`N = min(physical_cores - 1, L3_MB / 2)`), and identical Huge Pages privileges:

### Step A — `hartii-rx` (5-minute steady-state)
```powershell
# Confirm correctness first:
target\release\hartii-rx.exe test
target\release\hartii-rx.exe diff --cases 200

# Benchmark full 2.18 GiB dataset mode:
target\release\hartii-rx.exe bench --full --threads <N>
```

### Step B — `XMRig` (same thread count, same huge-pages setting)
```powershell
xmrig --bench=10M --threads=<N> --no-color
```
*(Or run both against a real pool at the same `--threads=<N>` for 5 minutes and record the 60s steady-state H/s after warmup.)*

## 2. Required Results Table

| Machine / OS | Threads & Huge Pages | `hartii-rx` v1.2.0 (H/s) | `XMRig` (H/s) | Ratio (`hartii-rx / XMRig`) | Dataset Build Time |
|---|---|---|---|---|---|
| Intel i7-1255U (Windows 11, laptop) | 12 thr | ~978–990 H/s | *(pending same-box XMRig run)* | *(pending)* | ~6.4 s |
| Desktop Ryzen / Core (TBD) | `min(cores-1, L3/2)` | *(pending)* | *(pending)* | *(pending)* | *(pending)* |

## 3. Honesty Note

- Laptop/desktop CPU RandomX mining typically nets **negative** after residential wall power (`$0.12/kWh`); always check `hartii-hub rig plan` with your real electricity rate.
- `hartii-hub` automatically prefers your own configured `rig.xmrig.path` over `hartii-rx (beta)` whenever set.
