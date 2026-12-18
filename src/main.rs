#![allow(dead_code)]
mod aes;
mod argon2;
mod asm;
mod blake2b;
mod dataset;
mod diff;
mod jit;
mod json;
mod miner;
mod mem;
mod status;
mod stratum;
mod superscalar;
mod vectors;
mod vm;

const VERSION: &str = env!("CARGO_PKG_VERSION");

use dataset::*;
use std::sync::Arc;
use vectors::*;
use vm::*;

fn t(name: &str, ok: bool, fails: &mut u32) {
    println!("{} {}", if ok { "PASS" } else { "FAIL" }, name);
    if !ok { *fails += 1; }
}

/// Milestone 1+2 vector gate (full tevador/RandomX suite including 1f ISUB_R edge case, AesGenerator1R, and SuperscalarHash).
fn cmd_test(args: &[String]) -> i32 {
    let mut fails = 0u32;
    if !aes::has_aesni() { eprintln!("AES-NI/SSE4.1 required"); return 2; }
    let vaes = is_x86_feature_detected!("vaes") && is_x86_feature_detected!("avx2");
    let avx2 = is_x86_feature_detected!("avx2");
    println!("hartii-rx {} vector gate (aes={}, argon2={})", VERSION, if vaes { "vaes-256" } else { "aesni-128" }, if avx2 { "avx2" } else { "scalar" });

    // AesGenerator1R official vector
    {
        let mut st = [0u8; 64];
        st[..32].copy_from_slice(&unhex(AES1R_IN_HEX));
        let mut out = [0u8; 64];
        aes::fill_aes_1rx4(&mut st, &mut out);
        t("AesGenerator1R official vector", hex(&out[..32]) == AES1R_OUT_HEX && hex(&st[..32]) == AES1R_OUT_HEX, &mut fails);
    }

    // SuperscalarHash generator 10 official program hashes
    {
        let mut gen = superscalar::Blake2Generator::new(b"test key 000", 0);
        let mut ok_ss = 0usize;
        for exp in SS_PROG_HASHES_000 {
            let p = superscalar::generate(&mut gen);
            let mut buf = Vec::with_capacity(p.instrs.len() * 8);
            for ins in &p.instrs {
                buf.push(ins.opcode as u8);
                buf.push(ins.dst);
                buf.push(ins.src);
                buf.push(ins.mod_);
                buf.extend_from_slice(&ins.imm32.to_le_bytes());
            }
            if hex(&blake2b::blake2b32(&buf)) == exp { ok_ss += 1; }
        }
        t("10 SuperscalarHash generator program hashes", ok_ss == SS_PROG_HASHES_000.len(), &mut fails);
    }

    for (d, e) in superscalar_recips() { t(&format!("reciprocal {}", d), superscalar::reciprocal(d) == e, &mut fails); }
    let engines: Vec<Engine> = if args.iter().any(|a| a == "--interp-only") { vec![Engine::Interp] } else { vec![Engine::Interp, Engine::Jit] };
    for key in ["test key 000", "test key 001"] {
        let t0 = std::time::Instant::now();
        let cache = Arc::new(Cache::new(key.as_bytes(), false).unwrap());
        println!("cache for \"{}\" built in {:.2} s", key, t0.elapsed().as_secs_f64());
        if key == "test key 000" {
            let w = cache.words();
            for (i, e) in CACHE_WORDS_000 { t(&format!("cache word {}", i), w[i] == e, &mut fails); }
            for (i, e) in DATASET_ITEMS_000 {
                let mut o = [0u64; 8];
                cache.item(i, &mut o);
                t(&format!("dataset item {} (jit)", i), o[0] == e, &mut fails);
                let r = superscalar::init_dataset_item_ref(w, &cache.progs, i);
                t(&format!("dataset item {} (interpreted ref == jit)", i), r == o, &mut fails);
            }
            // cross-check JIT vs reference on a spread of items
            let mut bad = 0;
            for i in (0..3000u64).map(|x| x * 11177 + 5) {
                let mut o = [0u64; 8];
                cache.item(i, &mut o);
                if superscalar::init_dataset_item_ref(w, &cache.progs, i) != o { bad += 1; }
            }
            t("3000 dataset items jit == reference", bad == 0, &mut fails);
        }
        // full mode needs the dataset: build it once per key with all threads for the JIT engine, light for interp
        for v in HASH_VECTORS.iter().filter(|v| v.key == key) {
            let input = input_of(v);
            let mut vm = Vm::new(Engine::Interp, None, Some(cache.clone()), true).unwrap();
            let t1 = std::time::Instant::now();
            let h = hex(&vm.hash(&input));
            t(&format!("hash {} light/interp ({} ms)", v.name, t1.elapsed().as_millis()), h == v.hash, &mut fails);
        }
        if engines.contains(&Engine::Jit) {
            let mut ds = Dataset::new(false).unwrap();
            let t0 = std::time::Instant::now();
            let n = std::thread::available_parallelism().map(|x| x.get()).unwrap_or(4);
            ds.build(&cache, n, &[]);
            println!("dataset built in {:.1} s on {} threads", t0.elapsed().as_secs_f64(), n);
            if key == "test key 000" {
                for (i, e) in DATASET_ITEMS_000 { t(&format!("filled dataset item {}", i), ds.item(i)[0] == e, &mut fails); }
            }
            {
                // interleaved JIT (two hashes per thread): official vectors, then 150 pairs against the single-hash JIT
                let mut v2 = Vm2::new(ds.ptr(), true, jit::Opts::default(), false).unwrap();
                let vs: Vec<_> = HASH_VECTORS.iter().filter(|v| v.key == key).collect();
                for w in 0..vs.len() {
                    let (x, y) = (&vs[w], &vs[(w + 1) % vs.len()]);
                    let (ix, iy) = (input_of(x), input_of(y));
                    let o = v2.hash2([&ix, &iy]);
                    t(&format!("hash2 [{}, {}] interleaved", x.name, y.name), hex(&o[0]) == x.hash && hex(&o[1]) == y.hash, &mut fails);
                }
                let mut v1 = Vm::new(Engine::Jit, Some(ds.ptr()), None, true).unwrap();
                let mut bad = 0;
                for i in 0..150 {
                    let (p, q) = (format!("pair-a-{}", i), format!("pair-b-{}-xx", i));
                    let o = v2.hash2([p.as_bytes(), q.as_bytes()]);
                    if o[0] != v1.hash(p.as_bytes()) || o[1] != v1.hash(q.as_bytes()) { bad += 1; }
                }
                t("150 interleaved pairs == single-hash JIT", bad == 0, &mut fails);
            }
            for wx in [true, false] {
                for v in HASH_VECTORS.iter().filter(|v| v.key == key) {
                    let input = input_of(v);
                    let mut vm = Vm::new(Engine::Jit, Some(ds.ptr()), None, wx).unwrap();
                    let t1 = std::time::Instant::now();
                    let h = hex(&vm.hash(&input));
                    t(&format!("hash {} full/jit wx={} ({} ms)", v.name, wx, t1.elapsed().as_millis()), h == v.hash, &mut fails);
                    let mut vi = Vm::new(Engine::Interp, Some(ds.ptr()), None, true).unwrap();
                    if wx { t(&format!("hash {} full/interp", v.name), hex(&vi.hash(&input)) == v.hash, &mut fails); }
                }
            }
        }
    }
    // Official "Hash test 1f (ISUB_R edge case)" (31-byte binary key)
    {
        let key_1f = unhex(KEY_1F_HEX);
        let in_1f = unhex(INPUT_1F_HEX);
        let t0 = std::time::Instant::now();
        let cache_1f = Arc::new(Cache::new(&key_1f, false).unwrap());
        println!("cache for 1f (31-byte key) built in {:.2} s", t0.elapsed().as_secs_f64());
        let mut vm = Vm::new(Engine::Interp, None, Some(cache_1f.clone()), true).unwrap();
        let t1 = std::time::Instant::now();
        let h = hex(&vm.hash(&in_1f));
        t(&format!("hash 1f (ISUB_R edge case) light/interp ({} ms)", t1.elapsed().as_millis()), h == HASH_1F, &mut fails);
        if engines.contains(&Engine::Jit) {
            let mut ds = Dataset::new(false).unwrap();
            let n = std::thread::available_parallelism().map(|x| x.get()).unwrap_or(4);
            ds.build(&cache_1f, n, &[]);
            let mut vj = Vm::new(Engine::Jit, Some(ds.ptr()), None, true).unwrap();
            t("hash 1f full/jit wx=true", hex(&vj.hash(&in_1f)) == HASH_1F, &mut fails);
            let mut v2 = Vm2::new(ds.ptr(), true, jit::Opts::default(), false).unwrap();
            let o = v2.hash2([&in_1f, &in_1f]);
            t("hash2 [1f, 1f] interleaved", hex(&o[0]) == HASH_1F && hex(&o[1]) == HASH_1F, &mut fails);
        }
    }
    println!("{}", if fails == 0 { "all vectors pass".to_string() } else { format!("{} FAILED", fails) });
    if fails == 0 { 0 } else { 1 }
}

fn superscalar_recips() -> Vec<(u32, u64)> { RECIPROCALS.to_vec() }


pub(crate) struct Args {
    cmd: String,
    kv: std::collections::HashMap<String, String>,
}
impl Args {
    fn parse(argv: &[String]) -> Result<Args, String> {
        const BOOL_FLAGS: &[&str] = &[
            "tls",
            "full",
            "light",
            "solo",
            "no-large-pages",
            "no-governor",
            "rwx",
            "interp-only",
            "per-core",
            "no-pin",
            "no-swap-movs",
            "no-mxcsr-skip",
            "large-scratch",
        ];
        const VALUE_FLAGS: &[&str] = &[
            "http-port",
            "threads",
            "minutes",
            "seconds",
            "core-seconds",
            "reserve-cores",
            "ways",
            "cpus",
            "priority",
            "prefetch",
            "wallet",
            "pool",
            "diff",
            "worker",
            "cases",
            "dump-cases",
            "iters",
            "out",
        ];
        let mut kv = std::collections::HashMap::new();
        let mut cmd = String::new();
        let mut i = 0;
        while i < argv.len() {
            let a = &argv[i];
            if a == "-h" || a == "--help" {
                kv.insert("help".to_string(), "1".into());
            } else if let Some(k) = a.strip_prefix("--") {
                if BOOL_FLAGS.contains(&k) {
                    kv.insert(k.to_string(), "1".into());
                } else if VALUE_FLAGS.contains(&k) {
                    i += 1;
                    let val = argv.get(i).ok_or_else(|| format!("missing value for --{}", k))?;
                    kv.insert(k.to_string(), val.clone());
                } else {
                    return Err(format!("unknown flag: --{}", json::sanitize_terminal(k, 64)));
                }
            } else if cmd.is_empty() {
                cmd = a.clone();
            }
            i += 1;
        }
        Ok(Args { cmd, kv })
    }
    fn has(&self, k: &str) -> bool { self.kv.contains_key(k) }
    fn num(&self, k: &str) -> Option<usize> { self.kv.get(k).and_then(|v| v.parse().ok()) }
    fn get(&self, k: &str) -> Option<&String> { self.kv.get(k) }
}

pub(crate) fn parse_pool_addr(pool: &str) -> Option<(String, u16)> {
    let (raw_host, port_str) = if let Some(rest) = pool.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        let p = after.strip_prefix(':')?;
        if h.is_empty() {
            return None;
        }
        (h, p)
    } else {
        let (h, p) = pool.rsplit_once(':')?;
        if h.is_empty() || h.contains(':') || h.contains('[') || h.contains(']') {
            return None;
        }
        (h, p)
    };
    let port = port_str.parse::<u16>().ok()?;
    if port == 0 {
        return None;
    }
    Some((raw_host.to_string(), port))
}

fn tune_file_threads() -> Option<usize> {
    let s = std::fs::read_to_string("hartii-rx.tune").ok()?;
    s.lines().find_map(|l| l.strip_prefix("threads=")?.trim().parse().ok())
}

fn tune_file_ways() -> Option<usize> {
    let s = std::fs::read_to_string("hartii-rx.tune").ok()?;
    s.lines().find_map(|l| l.strip_prefix("ways=")?.trim().parse().ok())
}

/// Auto thread selection respecting the RandomX 2 MiB L3 cache per thread rule unless overridden by `hartii-rx.tune`.
pub fn auto_thread_count(phys: usize, logical: usize, reserve: usize, l3_bytes: Option<usize>, tune_threads: Option<usize>) -> usize {
    let cap = logical.saturating_sub(reserve).max(1);
    if let Some(t) = tune_threads {
        return t.min(cap).max(1);
    }
    let base = phys.saturating_sub(reserve).max(1).min(cap);
    match l3_bytes {
        Some(l3) if l3 > 0 => {
            let l3_threads = (l3 / SCRATCH_BYTES).max(1);
            base.min(l3_threads).max(1)
        }
        _ => base,
    }
}

/// Thread counts probed by `hartii-rx tune threads`, including L3 / 2 MiB (1-way) and L3 / 4 MiB (2-way) cache-fit points.
pub fn tune_thread_candidates(phys: usize, logical: usize, reserve: usize, l3_bytes: Option<usize>) -> Vec<usize> {
    let logical = logical.max(1);
    let mut cands = vec![
        phys.saturating_sub(reserve).clamp(1, logical),
        phys.clamp(1, logical),
        logical.saturating_sub(reserve).clamp(1, logical),
        logical,
    ];
    if let Some(l3) = l3_bytes.filter(|&b| b > 0) {
        let l3_1w = (l3 / SCRATCH_BYTES).clamp(1, logical);
        let l3_2w = (l3 / (2 * SCRATCH_BYTES)).clamp(1, logical);
        cands.push(l3_1w);
        cands.push(l3_2w);
        cands.push(l3_1w.saturating_sub(1).max(1));
        cands.push((l3_1w + 1).min(logical));
    }
    cands.sort();
    cands.dedup();
    cands
}

pub(crate) fn validate_cli_args(a: &Args) -> Result<(), String> {
    if let Some(p) = a.get("http-port") {
        let port = p.parse::<u16>().map_err(|_| format!("invalid --http-port {:?} (must be 1..65535)", p))?;
        if port == 0 {
            return Err("invalid --http-port 0 (must be 1..65535)".into());
        }
    }
    if let Some(t) = a.get("threads") {
        if t != "auto" {
            let n = t.parse::<usize>().map_err(|_| format!("invalid --threads {:?} (use 'auto' or an integer >= 1)", t))?;
            if n == 0 {
                return Err("invalid --threads 0 (must be >= 1)".into());
            }
        }
    }
    if let Some(m) = a.get("minutes") {
        m.parse::<u64>().map_err(|_| format!("invalid --minutes {:?} (must be an integer >= 0)", m))?;
    }
    for k in ["seconds", "core-seconds", "reserve-cores"] {
        if let Some(v) = a.get(k) {
            v.parse::<usize>().map_err(|_| format!("invalid --{} {:?} (must be a non-negative integer)", k, v))?;
        }
    }
    if let Some(w) = a.get("ways") {
        let n = w.parse::<usize>().map_err(|_| format!("invalid --ways {:?} (must be 1 or 2)", w))?;
        if n != 1 && n != 2 {
            return Err(format!("invalid --ways {} (must be 1 or 2)", n));
        }
    }
    Ok(())
}

fn miner_cfg(a: &Args) -> miner::Config {
    let order = miner::cpu_order();
    let logical = order.len().max(1);
    let phys = miner::physical_cores();
    let reserve = a.num("reserve-cores").unwrap_or(1);
    let auto = || -> usize {
        auto_thread_count(phys, logical, reserve, mem::l3_cache_bytes(), tune_file_threads())
    };
    let threads = match a.get("threads").map(|s| s.as_str()) {
        None | Some("auto") => auto(),
        Some(n) => n.parse().unwrap_or(1).max(1),
    };
    let cpus: Vec<usize> = if let Some(l) = a.get("cpus") {
        l.split(',').filter_map(|x| x.trim().parse().ok()).collect()
    } else if a.has("no-pin") {
        vec![]
    } else {
        order.iter().cloned().cycle().take(threads).collect()
    };
    let below = a.get("priority").map_or(false, |p| p == "below");
    if below { mem::set_process_below_normal(); }
    let d = jit::Opts::default();
    let opts = jit::Opts {
        swap_movs: !a.has("no-swap-movs") && d.swap_movs,
        mxcsr_skip: !a.has("no-mxcsr-skip") && d.mxcsr_skip,
        prefetch: a.num("prefetch").map_or(d.prefetch, |p| p as u8),
    };
    miner::Config { ways: a.num("ways").or_else(tune_file_ways).unwrap_or(1).clamp(1, 2), opts, below_normal: below, large_scratch: a.has("large-scratch"), threads, light: a.has("light"), large_pages: !a.has("no-large-pages"), wx: !a.has("rwx"), cpus, vm_fault: miner::VmInitFault::None }
}

/// Hash with `cfg` on a prebuilt dataset for `secs` seconds after a short warm-up; returns H/s.
fn measure(cfg: &miner::Config, cache: &Arc<Cache>, ds: &Arc<Dataset>, key: &[u8], warm: f64, secs: f64) -> f64 {
    use std::time::{Duration, Instant};
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut m = miner::Miner::new(cfg.clone(), tx, Box::new(|_| {}));
    m.attach_prebuilt(cache.clone(), ds.clone(), key);
    m.set_job(miner::Job { session_gen: 0, id: "bench".into(), blob: vec![0u8; 76], target: 0 });
    std::thread::sleep(Duration::from_secs_f64(warm));
    let h = m.total_hashes();
    let t = Instant::now();
    std::thread::sleep(Duration::from_secs_f64(secs));
    let r = (m.total_hashes() - h) as f64 / t.elapsed().as_secs_f64();
    m.stop();
    r
}

/// Micro-benchmarks that pick JIT variants and thread counts. `tune jit` or `tune threads`.
fn cmd_tune(a: &Args, what: &str) -> i32 {
    if !aes::has_aesni() { eprintln!("AES-NI/SSE4.1 required"); return 2; }
    if what != "jit" && what != "threads" {
        eprintln!("unknown tune target {:?} (expected 'jit' or 'threads')", json::sanitize_terminal(what, 64));
        return 2;
    }
    if let Err(e) = validate_cli_args(a) { eprintln!("{}", e); return 2; }
    let mut cfg = miner_cfg(a);
    let mt_cfg = cfg.clone();
    let key = b"tune key";
    let cache = Arc::new(Cache::new(key, false).unwrap());
    let mut ds_raw = Dataset::new(cfg.large_pages).unwrap();
    let t0 = std::time::Instant::now();
    let order = miner::cpu_order();
    ds_raw.build(&cache, order.len().max(1), &order);
    let ds = Arc::new(ds_raw);
    println!("dataset built in {:.1} s ({} pages)", t0.elapsed().as_secs_f64(), if ds.mem.large { "large" } else { "4 KiB" });
    if what == "jit" {
        cfg.threads = 1;
        cfg.cpus = vec![order[0]];
        let secs = a.num("seconds").unwrap_or(2) as f64;
        let base = cfg.clone();
        let mut rows: Vec<(String, f64)> = vec![];
        let variants: Vec<(String, miner::Config)> = {
            let mut v = vec![("default 1T (swap=3 movs, mxcsr skip, prefetch T0, W^X)".to_string(), base.clone())];
            let mut c = base.clone(); c.opts.swap_movs = false; v.push(("ISWAP_R as xchg (1T)".into(), c));
            let mut c = base.clone(); c.opts.mxcsr_skip = false; v.push(("CFROUND always ldmxcsr (1T)".into(), c));
            for (p, n) in [(0u8, "no dataset prefetch (1T)"), (2, "prefetchnta (1T)"), (3, "prefetcht1 (1T)")] { let mut c = base.clone(); c.opts.prefetch = p; v.push((n.into(), c)); }
            let mut c = base.clone(); c.wx = false; v.push(("RWX buffer (no W^X flips, 1T)".into(), c));
            let mut c = base.clone(); c.large_scratch = true; v.push(("large-page scratchpad (1T, falls back to 4 KiB)".into(), c));
            let mut c = base.clone(); c.ways = 2; v.push(("2 hashes interleaved per thread (1T)".into(), c));
            v
        };
        // two passes, interleaved, to average out drift
        for pass in 0..2 {
            for (i, (n, c)) in variants.iter().enumerate() {
                let hr = measure(c, &cache, &ds, key, 0.5, secs);
                if pass == 0 { rows.push((n.clone(), hr)); } else { rows[i].1 = (rows[i].1 + hr) / 2.0; }
            }
        }
        // Multi-thread W^X vs RWX contention A/B (VirtualProtect/mprotect lock & cross-core TLB shootdowns only show across threads!)
        let mt_threads = if a.get("threads").is_some() { mt_cfg.threads } else { mt_cfg.threads.max(2.min(order.len().max(1))) };
        let mut mt_wx = mt_cfg.clone();
        mt_wx.threads = mt_threads;
        mt_wx.cpus = if a.has("no-pin") { vec![] } else { order.iter().cloned().cycle().take(mt_threads).collect() };
        mt_wx.wx = true;
        let mut mt_rwx = mt_wx.clone();
        mt_rwx.wx = false;
        let (mut wx_hr, mut rwx_hr) = (0.0f64, 0.0f64);
        for pass in 0..2 {
            let h1 = measure(&mt_wx, &cache, &ds, key, 0.5, secs);
            let h2 = measure(&mt_rwx, &cache, &ds, key, 0.5, secs);
            if pass == 0 { wx_hr = h1; rwx_hr = h2; } else { wx_hr = (wx_hr + h1) / 2.0; rwx_hr = (rwx_hr + h2) / 2.0; }
        }
        // per-iteration cost vs fixed per-hash cost (single thread on the first P-core)
        {
            mem::pin_current_thread(order[0]);
            let mut vm = Vm::new(Engine::Jit, Some(ds.ptr()), None, true).unwrap();
            let time = |vm: &mut Vm, it: u32, n: u32| -> f64 {
                vm.iterations = it;
                vm.hash(b"x");
                let t = std::time::Instant::now();
                for _ in 0..n { vm.hash(b"x"); }
                t.elapsed().as_secs_f64() / n as f64
            };
            let t_full = time(&mut vm, 2048, 40);
            let t_quarter = time(&mut vm, 512, 80);
            let per_iter = (t_full - t_quarter) / (1536.0 * 8.0);
            let fixed = t_full - per_iter * 2048.0 * 8.0;
            println!("hash {:.3} ms = fixed {:.3} ms (AES fill+hash, blake2b, decode/patch, W^X) + 16384 iterations x {:.1} ns", t_full * 1e3, fixed * 1e3, per_iter * 1e9);
            let mut sp = vec![0u8; SCRATCH_BYTES];
            let mut st = [1u8; 64];
            let t = std::time::Instant::now();
            for _ in 0..50 { aes::fill_aes_1rx4(&mut st, &mut sp); }
            let fill = t.elapsed().as_secs_f64() / 50.0;
            let mut o = [0u8; 64];
            let t = std::time::Instant::now();
            for _ in 0..50 { aes::hash_aes_1rx4(&sp, &mut o); }
            let hsh = t.elapsed().as_secs_f64() / 50.0;
            println!("AES scratchpad fill {:.3} ms ({:.1} GB/s), AES hash {:.3} ms ({:.1} GB/s)", fill * 1e3, 2.097152e-3 / fill, hsh * 1e3, 2.097152e-3 / hsh);
        }
        let b = rows[0].1;
        for (n, h) in &rows { println!("{:<58} {:>8.2} H/s  ({:+.1}% vs 1T default)", n, h, (h / b - 1.0) * 100.0); }
        println!("--- multi-thread W^X contention ({} threads) ---", mt_threads);
        println!("{:<58} {:>8.2} H/s  (baseline)", format!("W^X page-flip protection ({}T)", mt_threads), wx_hr);
        println!("{:<58} {:>8.2} H/s  ({:+.1}% vs {}T W^X)", format!("RWX buffer --rwx (no W^X syscalls/shootdowns, {}T)", mt_threads), rwx_hr, if wx_hr > 0.0 { (rwx_hr / wx_hr - 1.0) * 100.0 } else { 0.0 }, mt_threads);
    } else {
        let phys = miner::physical_cores();
        let reserve = a.num("reserve-cores").unwrap_or(1);
        let logical = order.len().max(1);
        let l3 = mem::l3_cache_bytes();
        if let Some(bytes) = l3 {
            println!("detected L3 cache: {:.1} MiB (~{} threads at 2 MiB/thread)", bytes as f64 / (1024.0 * 1024.0), (bytes / SCRATCH_BYTES).max(1));
        }
        let secs = a.num("seconds").unwrap_or(4) as f64;
        let cands = tune_thread_candidates(phys, logical, reserve, l3);
        let mut best = (0usize, 1usize, 0.0f64);
        for c in cands {
            for ways in [1usize, 2] {
                let mut cc = cfg.clone();
                cc.threads = c;
                cc.ways = ways;
                cc.cpus = if a.has("no-pin") {
                    vec![]
                } else {
                    order.iter().cloned().cycle().take(c).collect()
                };
                let hr = measure(&cc, &cache, &ds, key, 1.5, secs);
                println!("{} threads x {} way: {:.1} H/s", c, ways, hr);
                if hr > best.2 * 1.02 { best = (c, ways, hr); }
            }
        }
        if best.2 > 0.0 {
            println!("best: {} threads x {} way ({:.1} H/s) -> written to hartii-rx.tune", best.0, best.1, best.2);
            let _ = std::fs::write("hartii-rx.tune", format!("threads={}\nways={}\n", best.0, best.1));
        } else {
            println!("warning: no positive hashrate measured; hartii-rx.tune was not written");
        }
    }
    0
}

fn fmt_hr(x: f64) -> String { if x >= 100.0 { format!("{:.0}", x) } else { format!("{:.2}", x) } }

fn cmd_bench(a: &Args) -> i32 {
    use std::time::{Duration, Instant};
    if !aes::has_aesni() { eprintln!("AES-NI/SSE4.1 required"); return 2; }
    if let Err(e) = validate_cli_args(a) { eprintln!("{}", e); return 2; }
    let cfg = miner_cfg(a);
    let topo = mem::cpu_topology();
    let l3_mib = mem::l3_cache_bytes().map(|b| format!("{:.1} MiB L3, ", b as f64 / (1024.0 * 1024.0))).unwrap_or_default();
    println!("hartii-rx {} bench: {} logical CPUs, {} physical cores, {}threads {}, pin order {:?}", VERSION, topo.len().max(1), miner::physical_cores(), l3_mib, cfg.threads, cfg.cpus);
    let key = b"bench key";
    let t0 = Instant::now();
    let cache = Arc::new(Cache::new(key, false).unwrap());
    println!("cache fill (Argon2d, 1 thread, AVX2) + superscalar programs + JIT: {:.2} s", t0.elapsed().as_secs_f64());
    let mut it = [0u64; 8];
    let t1 = Instant::now();
    for i in 0..20000u64 { cache.item(i * 7, &mut it); }
    let us = t1.elapsed().as_secs_f64() / 20000.0 * 1e6;
    println!("dataset item: {:.2} us/item/thread (JIT) -> full dataset ~ {:.1} s on {} threads", us, us * DATASET_ITEMS as f64 / 1e6 / cfg.threads as f64, cfg.threads);
    let secs = a.num("seconds").unwrap_or(10) as u64;
    {
        let mut vm = Vm::new(Engine::Interp, None, Some(cache.clone()), true).unwrap();
        if let Some(c) = cfg.cpus.first() { mem::pin_current_thread(*c); }
        vm.hash(b"bench");
        let t = Instant::now();
        let mut n = 0;
        while t.elapsed() < Duration::from_secs(3) { vm.hash(b"bench"); n += 1; }
        println!("light mode (cache only, interpreter + JIT items), 1 thread: {:.2} H/s", n as f64 / t.elapsed().as_secs_f64());
    }
    if !a.has("full") {
        println!("add --full to build the 2 GiB dataset and measure full-mode H/s");
        return 0;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut m = miner::Miner::new(cfg.clone(), tx, Box::new(|s| println!("{}", s)));
    let tb = Instant::now();
    m.set_seed(key).unwrap();
    println!("cache + dataset + workers ready in {:.1} s", tb.elapsed().as_secs_f64());
    let blob = vec![0u8; 76];
    m.set_job(miner::Job { session_gen: 0, id: "bench".into(), blob, target: 0 });
    std::thread::sleep(Duration::from_secs(2));
    let h0 = m.total_hashes();
    let ts = Instant::now();
    let mut last = (h0, ts);
    while ts.elapsed() < Duration::from_secs(secs) {
        std::thread::sleep(Duration::from_secs(5.min(secs)));
        let h = m.total_hashes();
        let now = Instant::now();
        println!("full mode, {} threads: {} H/s", cfg.threads, fmt_hr((h - last.0) as f64 / (now - last.1).as_secs_f64()));
        last = (h, now);
    }
    let total = (m.total_hashes() - h0) as f64 / ts.elapsed().as_secs_f64();
    println!("full mode average: {} H/s ({} threads, {:.0} s)", fmt_hr(total), cfg.threads, ts.elapsed().as_secs_f64());
    let _ = rx;
    m.stop();
    if a.has("per-core") {
        // single worker pinned to one CPU at a time: first P-core CPU, then the first E-core CPU
        let order = miner::cpu_order();
        let mut picks: Vec<(String, usize)> = vec![];
        if let Some(p) = topo.iter().map(|c| c.eff_class).max() {
            if let Some(c) = order.iter().find(|&&c| topo.iter().any(|x| x.cpu == c && x.eff_class == p)) { picks.push(("P-core".into(), *c)); }
            if let Some(mn) = topo.iter().map(|c| c.eff_class).min() { if mn != p { if let Some(c) = order.iter().find(|&&c| topo.iter().any(|x| x.cpu == c && x.eff_class == mn)) { picks.push(("E-core".into(), *c)); } } }
        }
        let (_c, ds) = m.prebuilt().unwrap();
        for (name, cpu) in picks {
            let (tx2, _rx2) = std::sync::mpsc::channel();
            let mut c1 = cfg.clone();
            c1.threads = 1;
            c1.cpus = vec![cpu];
            let mut m1 = miner::Miner::new(c1, tx2, Box::new(|_| {}));
            m1.attach_prebuilt(cache.clone(), ds.clone(), key);
            m1.set_job(miner::Job { session_gen: 0, id: "bench".into(), blob: vec![0u8; 76], target: 0 });
            std::thread::sleep(Duration::from_secs(2));
            let h = m1.total_hashes();
            let t = Instant::now();
            std::thread::sleep(Duration::from_secs(a.num("core-seconds").unwrap_or(8) as u64));
            println!("1 thread alone on {} (cpu {}): {} H/s", name, cpu, fmt_hr((m1.total_hashes() - h) as f64 / t.elapsed().as_secs_f64()));
            m1.stop();
        }
    }
    0
}

/// Sleep for `secs` in 250 ms slices, returning `true` early if the `--minutes` limit expires.
fn sleep_with_limit(secs: u64, started: std::time::Instant, minutes: u64) -> bool {
    use std::time::{Duration, Instant};
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if minutes > 0 && started.elapsed() > Duration::from_secs(minutes * 60) {
            return true;
        }
        let rem = end.saturating_duration_since(Instant::now()).min(Duration::from_millis(250));
        std::thread::sleep(rem);
    }
    minutes > 0 && started.elapsed() > Duration::from_secs(minutes * 60)
}

fn cmd_mine(a: &Args) -> i32 {
    use std::sync::atomic::Ordering::Relaxed;
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::{Duration, Instant};
    if !aes::has_aesni() { eprintln!("AES-NI/SSE4.1 required"); return 2; }
    if let Err(e) = validate_cli_args(a) { eprintln!("{}", e); return 2; }
    let wallet = match a.get("wallet") { Some(w) => w.clone(), None => { eprintln!("mine needs --wallet <your Monero address>. Nothing was started."); return 2; } };
    let wb = wallet.as_bytes();
    let b58 = wb.iter().all(|c| c.is_ascii_alphanumeric() && !b"0OIl".contains(c));
    if !(((wb.len() == 95) && (wb[0] == b'4' || wb[0] == b'8')) || (wb.len() == 106 && wb[0] == b'4')) || !b58 {
        eprintln!("that does not look like a Monero address (95 chars starting with 4 or 8). Nothing was started.");
        return 2;
    }
    let pool = match a.get("pool") { Some(p) => p.clone(), None => { eprintln!("mine needs --pool host:port"); return 2; } };
    if a.has("tls") {
        eprintln!("this zero-dependency build speaks plain TCP only. Use a non-TLS pool port or a local TLS tunnel (e.g. stunnel).");
        return 2;
    }
    let (host, port) = match parse_pool_addr(&pool) {
        Some(hp) => hp,
        None => { eprintln!("--pool must be host:port (or [ipv6]:port)"); return 2; }
    };
    let clean_host = json::sanitize_terminal(&host, 128);
    let pool_disp = if clean_host.contains(':') { format!("[{}]:{}", clean_host, port) } else { format!("{}:{}", clean_host, port) };
    let login = match a.get("diff") { Some(d) => format!("{}+{}", wallet, d), None => wallet.clone() };
    let pass = a.get("worker").cloned().unwrap_or_else(|| "hartii".into());
    let minutes = a.get("minutes").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let http_port = a.get("http-port").and_then(|s| s.parse::<u16>().ok());
    let cfg = miner_cfg(a);
    let started = Instant::now();
    let log = move |s: &str| println!("[{:>6.0}s] {}", started.elapsed().as_secs_f64(), s);
    let mode_str = if cfg.light { "light" } else { "full" };
    log(&format!("hartii-rx {}: {} mode, {} threads, pool {}", VERSION, mode_str, cfg.threads, pool_disp));

    let live_status = Arc::new(status::LiveStatus::new(
        VERSION,
        mode_str,
        pool_disp,
        cfg.threads,
    ));
    if let Some(hp) = http_port {
        match status::spawn_live(hp, live_status.clone()) {
            Ok(bound) => log(&format!("http status API listening on http://127.0.0.1:{}/status", bound)),
            Err(e) => { eprintln!("{}", e); return 2; }
        }
    }

    let (sh_tx, sh_rx) = channel();
    let mut m = miner::Miner::new(cfg.clone(), sh_tx, Box::new(move |s| println!("[{:>6.0}s] {}", started.elapsed().as_secs_f64(), s)));
    live_status.attach_miner(m.shared.clone());

    let (mut acc, mut rej, mut reconnects) = (0u32, 0u32, 0u32);
    let mut session_gen = 0u64;
    let mut backoff = stratum::Backoff::new(2, 60, Duration::from_secs(30));
    let timeouts = stratum::Timeouts::default();
    let mut gov = miner::Governor::new(cfg.threads);
    let mut active_seed: Vec<u8> = Vec::new();
    let mut hinted_4k = false;

    'outer: loop {
        m.clear_job();
        while sh_rx.try_recv().is_ok() {}
        live_status.connected.store(false, Relaxed);
        live_status.reset_rate_window(m.total_hashes());

        if minutes > 0 && started.elapsed() > Duration::from_secs(minutes * 60) {
            log("time limit reached, stopping");
            m.stop();
            return 0;
        }
        let (ev_tx, ev_rx) = channel();
        let mut st = match stratum::Stratum::connect_with_timeouts(&host, port, &login, &pass, ev_tx, timeouts) {
            Ok(s) => {
                backoff.on_connected();
                s
            }
            Err(e) => {
                let wait = backoff.next_delay();
                log(&format!("pool error: {} (reconnecting in {} s)", json::sanitize_terminal(&e, 160), wait));
                reconnects += 1;
                live_status.reconnects.store(reconnects, Relaxed);
                if sleep_with_limit(wait, started, minutes) {
                    log("time limit reached, stopping");
                    m.stop();
                    return 0;
                }
                continue;
            }
        };
        session_gen = session_gen.wrapping_add(1);
        let session_started = Instant::now();
        let mut rpc = stratum::RpcTracker::new(session_started);
        let mut rpc_confirmed = false;
        live_status.connected.store(true, Relaxed);
        live_status.reconnects.store(reconnects, Relaxed);
        live_status.reset_rate_window(m.total_hashes());
        let login_now = Instant::now();
        let mut last_hashes = (m.total_hashes(), login_now);
        let mut last_status = login_now;
        log("logged in");

        let mut cur_job = String::new();
        let mut diff = 0.0f64;
        let mut height = 0u64;
        let mut last_keep = Instant::now();
        let mut disconnect_reason: Option<String> = None;

        loop {
            let mut events = Vec::new();
            match ev_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(ev) => {
                    events.push(ev);
                    while let Ok(ev) = ev_rx.try_recv() {
                        events.push(ev);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    disconnect_reason = Some("reader exited".into());
                }
            }

            let mut latest_job: Option<stratum::PoolJob> = None;
            for ev in events {
                match ev {
                    stratum::Event::Job(j) => {
                        rpc.record_rx(Instant::now());
                        if j.seed.is_empty() {
                            log("pool error: pool sent no seed_hash");
                            continue;
                        }
                        latest_job = Some(j);
                    }
                    stratum::Event::BadJob(why) => {
                        rpc.record_rx(Instant::now());
                        log(&format!("pool sent unusable job: {}", json::sanitize_terminal(&why, 160)));
                    }
                    stratum::Event::Reply(id, ok, err) => {
                        match rpc.handle_reply(id, Instant::now()) {
                            Some(true) => {
                                if ok {
                                    acc += 1;
                                    rpc_confirmed = true;
                                    live_status.accepted.store(acc, Relaxed);
                                    log(&format!("share ACCEPTED ({} accepted / {} rejected)", acc, rej));
                                } else {
                                    rej += 1;
                                    live_status.rejected.store(rej, Relaxed);
                                    log(&format!("share REJECTED {}", json::sanitize_terminal(&err, 160)));
                                }
                            }
                            Some(false) => {
                                if ok {
                                    rpc_confirmed = true;
                                }
                            }
                            None => {}
                        }
                    }
                    stratum::Event::Closed(why) => {
                        disconnect_reason = Some(json::sanitize_terminal(&why, 160));
                    }
                }
            }

            if disconnect_reason.is_none() {
                if let Some(j) = latest_job {
                    let seed_changed = j.seed != active_seed;
                    if let Err(e) = m.set_seed(&j.seed) {
                        eprintln!("{}", json::sanitize_terminal(&e, 200));
                        m.stop();
                        st.close();
                        return 1;
                    }
                    if seed_changed {
                        active_seed = j.seed.clone();
                    }
                    let got_large = m.large_pages();
                    let live_n = m.worker_count().max(1);
                    live_status.large_pages.store(got_large, Relaxed);
                    live_status.threads.store(live_n, Relaxed);
                    if gov.max != live_n {
                        gov.max = live_n;
                        gov.active = gov.active.min(gov.max);
                    }
                    if !cfg.light && cfg.large_pages && !got_large && !hinted_4k {
                        hinted_4k = true;
                        log("hint: enable OS 2 MiB huge pages (Windows 'Lock pages in memory' / Linux vm.nr_hugepages=1168) for higher RandomX H/s");
                    }
                    cur_job = j.job_id.clone();
                    diff = j.difficulty;
                    if j.height > 0 { height = j.height; }
                    live_status.height.store(height, Relaxed);
                    live_status.set_difficulty(diff);
                    m.set_job(miner::Job { session_gen, id: j.job_id, blob: j.blob, target: j.target });
                    if seed_changed {
                        let now = Instant::now();
                        last_hashes = (m.total_hashes(), now);
                        last_status = now;
                        live_status.reset_rate_window(last_hashes.0);
                    }
                }
            }

            backoff.check_stable(session_started.elapsed(), !cur_job.is_empty(), rpc_confirmed);

            if disconnect_reason.is_none() {
                while let Ok(s) = sh_rx.try_recv() {
                    if !miner::share_is_fresh(&s, session_gen, &cur_job) { continue; }
                    log(&format!("share found (nonce {}), submitting", vectors::hex(&s.nonce.to_le_bytes())));
                    match st.submit(&s.job_id, s.nonce, &s.result) {
                        Ok(id) => rpc.record_submit(id, Instant::now()),
                        Err(e) => {
                            disconnect_reason = Some(format!("submit write failed: {}", json::sanitize_terminal(&e, 120)));
                            break;
                        }
                    }
                }
            }

            if disconnect_reason.is_none() && last_keep.elapsed() > Duration::from_secs(30) {
                match st.keepalive() {
                    Ok(id) => {
                        rpc.record_ping(id, Instant::now());
                        last_keep = Instant::now();
                    }
                    Err(e) => {
                        disconnect_reason = Some(format!("keepalive write failed: {}", json::sanitize_terminal(&e, 120)));
                    }
                }
            }

            if disconnect_reason.is_none() {
                if let Err(why) = rpc.check_timeouts(Instant::now(), &timeouts) {
                    disconnect_reason = Some(why.to_string());
                }
            }

            if let Some(why) = disconnect_reason {
                m.clear_job();
                while sh_rx.try_recv().is_ok() {}
                live_status.connected.store(false, Relaxed);
                live_status.reset_rate_window(m.total_hashes());
                st.close();
                let wait = backoff.next_delay();
                log(&format!("pool connection lost ({}), workers paused, reconnecting in {} s", why, wait));
                reconnects += 1;
                live_status.reconnects.store(reconnects, Relaxed);
                if sleep_with_limit(wait, started, minutes) {
                    log("time limit reached, stopping");
                    m.stop();
                    return 0;
                }
                continue 'outer;
            }

            if last_status.elapsed() > Duration::from_secs(15) {
                let h = m.total_hashes();
                let now = Instant::now();
                let dt = (now - last_hashes.1).as_secs_f64();
                let hr = h.saturating_sub(last_hashes.0) as f64 / dt.max(1e-6);
                last_hashes = (h, now);
                last_status = now;
                live_status.set_hashrate(hr);
                if !a.has("no-governor") && !cur_job.is_empty() && dt >= 5.0 {
                    let want = gov.update(hr);
                    if want != m.active() {
                        log(&format!("governor: {} active workers (hashrate window {} H/s)", want, fmt_hr(hr)));
                        m.set_active(want);
                    }
                }
                let h_str = if height > 0 { height.to_string() } else { "?".into() };
                let eta = if hr > 0.0 && diff > 0.0 { format!(" | ~{} s/share expected at diff {}", fmt_hr(diff / hr), fmt_hr(diff)) } else { String::new() };
                log(&format!("{} H/s | shares {} ok / {} rejected | height {}{}", fmt_hr(hr), acc, rej, h_str, eta));
            }
            if minutes > 0 && started.elapsed() > Duration::from_secs(minutes * 60) {
                log("time limit reached, stopping");
                m.stop();
                st.close();
                return 0;
            }
        }
    }
}

fn print_usage() {
    println!("hartii-rx {} (pure-Rust Monero RandomX rx/0 miner, x86-64 JIT)\n  hartii-rx test [--interp-only]\n  hartii-rx diff [--cases N] [--iters N]\n  hartii-rx bench [--full] [--threads N] [--seconds S] [--per-core] [--light]\n  hartii-rx tune [jit|threads]\n  hartii-rx mine --pool host:port --wallet <addr> [--threads auto|N] [--minutes M] [--diff D] [--light] [--worker NAME] [--http-port PORT]\n  flags: --cpus 0,2,4 --no-pin --no-large-pages --no-governor --priority below --ways 1|2 --rwx --version", VERSION);
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.iter().any(|x| x == "--version" || x == "-V") {
        println!("hartii-rx {}", VERSION);
        std::process::exit(0);
    }
    let a = match Args::parse(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{}", e);
            print_usage();
            std::process::exit(2);
        }
    };
    if a.has("help") || a.cmd.is_empty() || a.cmd == "help" {
        print_usage();
        std::process::exit(0);
    }
    let code = match a.cmd.as_str() {
        "test" => cmd_test(&argv[1..]),
        "diff" => diff::cmd_diff(&argv[1..]),
        "bench" => cmd_bench(&a),
        "mine" => cmd_mine(&a),
        "tune" => cmd_tune(&a, argv.get(1).map(|s| s.as_str()).filter(|s| !s.starts_with("--")).unwrap_or("jit")),
        other => {
            eprintln!("unknown subcommand: {:?}", other);
            print_usage();
            2
        }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_threads_and_tune_candidates_respect_2mib_l3_rule() {
        // Intel i7-1255U: 10 phys, 12 logical, 12 MiB L3 -> 12 MiB / 2 MiB = 6 threads (not 9!)
        let l3_12m = Some(12 * 1024 * 1024);
        assert_eq!(auto_thread_count(10, 12, 1, l3_12m, None), 6, "auto threads must cap at L3 / 2 MiB");
        // Explicit tune file overrides default L3 heuristic up to logical - reserve
        assert_eq!(auto_thread_count(10, 12, 1, l3_12m, Some(8)), 8);

        let cands = tune_thread_candidates(10, 12, 1, l3_12m);
        assert!(cands.contains(&6), "tune threads must include L3/2MiB candidate (6), got {:?}", cands);
        assert!(cands.contains(&3), "tune threads must include L3/4MiB 2-way candidate (3), got {:?}", cands);

        // AMD Ryzen 7 7700X: 8 phys, 16 logical, 32 MiB L3 -> min(8-1, 16) = 7 auto
        let l3_32m = Some(32 * 1024 * 1024);
        assert_eq!(auto_thread_count(8, 16, 1, l3_32m, None), 7);
    }

    #[test]
    fn args_parse_rejects_unknown_flags_and_missing_values() {
        let parse_vec = |xs: &[&str]| -> Result<Args, String> {
            let v: Vec<String> = xs.iter().map(|s| s.to_string()).collect();
            Args::parse(&v)
        };
        assert!(parse_vec(&["mine", "--bogus"]).is_err(), "unknown flag must fail");
        assert!(parse_vec(&["mine", "--unknown-flag", "123"]).is_err(), "unknown value flag must fail");
        assert!(parse_vec(&["mine", "--http-port"]).is_err(), "missing flag value must fail");
        assert!(parse_vec(&["mine", "--pool", "[::1]:3333", "--threads", "auto", "--no-pin"]).is_ok());
        assert!(parse_vec(&["diff", "--cases", "200", "--iters", "24"]).is_ok());
    }

    #[test]
    fn parse_pool_addr_handles_ipv4_hostname_and_ipv6() {
        assert_eq!(parse_pool_addr("pool.example.com:3333"), Some(("pool.example.com".into(), 3333)));
        assert_eq!(parse_pool_addr("127.0.0.1:4444"), Some(("127.0.0.1".into(), 4444)));
        assert_eq!(parse_pool_addr("[::1]:3333"), Some(("::1".into(), 3333)));
        assert_eq!(parse_pool_addr("[2001:db8::1]:18080"), Some(("2001:db8::1".into(), 18080)));
        for bad in ["pool", "pool:0", "pool:99999", ":3333", "[]:3333", "[::1]", "::1:3333", "[::1:3333", "host]:3333"] {
            assert_eq!(parse_pool_addr(bad), None, "pool {:?} must be rejected", bad);
        }
    }

    #[test]
    fn cli_strict_validation_rejects_invalid_ports_threads_minutes() {
        let parse_vec = |xs: &[&str]| -> Args {
            let v: Vec<String> = xs.iter().map(|s| s.to_string()).collect();
            Args::parse(&v).unwrap()
        };
        assert!(validate_cli_args(&parse_vec(&["mine", "--http-port", "70000"])).is_err(), "port > 65535 must fail");
        assert!(validate_cli_args(&parse_vec(&["mine", "--http-port", "0"])).is_err(), "port 0 must fail");
        assert!(validate_cli_args(&parse_vec(&["mine", "--threads", "8x"])).is_err(), "non-numeric threads must fail");
        assert!(validate_cli_args(&parse_vec(&["mine", "--minutes", "abc"])).is_err(), "non-numeric minutes must fail");
        assert!(validate_cli_args(&parse_vec(&["mine", "--threads", "auto", "--http-port", "18088", "--minutes", "15"])).is_ok());
    }

    #[test]
    fn version_and_docs_fence() {
        let cargo_toml = include_str!("../Cargo.toml");
        let readme = include_str!("../README.md");
        let changelog = include_str!("../CHANGELOG.md");

        assert_eq!(VERSION, "1.4.0");
        assert!(cargo_toml.contains("version = \"1.4.0\""));
        assert!(cargo_toml.contains("rust-version = \"1.89\""));
        // Enforce zero external dependencies policy
        let deps_sec = cargo_toml.split("[dependencies]").nth(1).unwrap_or("");
        let deps_body = deps_sec.split("\n[").next().unwrap_or("");
        assert!(
            deps_body.lines().all(|l| l.trim().is_empty() || l.trim().starts_with('#')),
            "zero-dependency policy violated in Cargo.toml: {:?}",
            deps_body
        );

        let first_readme = readme.lines().next().unwrap_or("");
        assert!(first_readme.contains(&format!("v{}", VERSION)), "README title version drift: {}", first_readme);
        assert!(readme.contains("1.89+"), "README must state Rust 1.89+ MSRV");
        assert!(readme.contains("+stable-x86_64-pc-windows-gnu"), "README must document Windows GNU build");
        assert!(!readme.contains("$/day") && !readme.contains("~$0."), "README must not contain dollar profit framing");

        let top_release = changelog.lines().find(|l| l.starts_with("## ")).unwrap_or("");
        assert!(top_release.starts_with(&format!("## {}", VERSION)), "CHANGELOG top release drift: {}", top_release);
    }
}
