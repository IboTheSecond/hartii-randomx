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

/// Milestone 1+2 vector gate.
fn cmd_test(args: &[String]) -> i32 {
    let mut fails = 0u32;
    if !aes::has_aesni() { eprintln!("AES-NI/SSE4.1 required"); return 2; }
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
            let ds = Dataset::new(false).unwrap();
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
    println!("{}", if fails == 0 { "all vectors pass".to_string() } else { format!("{} FAILED", fails) });
    if fails == 0 { 0 } else { 1 }
}

fn superscalar_recips() -> Vec<(u32, u64)> { RECIPROCALS.to_vec() }


struct Args {
    cmd: String,
    kv: std::collections::HashMap<String, String>,
}
impl Args {
    fn parse(argv: &[String]) -> Args {
        let mut kv = std::collections::HashMap::new();
        let mut cmd = String::new();
        let mut i = 0;
        while i < argv.len() {
            let a = &argv[i];
            if let Some(k) = a.strip_prefix("--") {
                if ["tls", "full", "light", "solo", "no-large-pages", "no-governor", "rwx", "interp-only", "per-core", "no-pin", "no-swap-movs", "no-mxcsr-skip", "large-scratch"].contains(&k) {
                    kv.insert(k.to_string(), "1".into());
                } else {
                    i += 1;
                    kv.insert(k.to_string(), argv.get(i).cloned().unwrap_or_default());
                }
            } else if cmd.is_empty() {
                cmd = a.clone();
            }
            i += 1;
        }
        Args { cmd, kv }
    }
    fn has(&self, k: &str) -> bool { self.kv.contains_key(k) }
    fn num(&self, k: &str) -> Option<usize> { self.kv.get(k).and_then(|v| v.parse().ok()) }
    fn get(&self, k: &str) -> Option<&String> { self.kv.get(k) }
}

fn tune_file_threads() -> Option<usize> {
    let s = std::fs::read_to_string("hartii-rx.tune").ok()?;
    s.lines().find_map(|l| l.strip_prefix("threads=")?.trim().parse().ok())
}

fn tune_file_ways() -> Option<usize> {
    let s = std::fs::read_to_string("hartii-rx.tune").ok()?;
    s.lines().find_map(|l| l.strip_prefix("ways=")?.trim().parse().ok())
}

fn miner_cfg(a: &Args) -> miner::Config {
    let order = miner::cpu_order();
    let logical = order.len().max(1);
    let phys = miner::physical_cores();
    let reserve = a.num("reserve-cores").unwrap_or(1);
    let auto = || -> usize {
        let cap = logical.saturating_sub(reserve).max(1);
        match tune_file_threads() { Some(t) => t.min(cap), None => phys.saturating_sub(reserve).max(1) }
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
    miner::Config { ways: a.num("ways").or_else(tune_file_ways).unwrap_or(1).clamp(1, 2), opts, below_normal: below, large_scratch: a.has("large-scratch"), threads, light: a.has("light"), large_pages: !a.has("no-large-pages"), wx: !a.has("rwx"), cpus }
}

/// Hash with `cfg` on a prebuilt dataset for `secs` seconds after a short warm-up; returns H/s.
fn measure(cfg: &miner::Config, cache: &Arc<Cache>, ds: &Arc<Dataset>, key: &[u8], warm: f64, secs: f64) -> f64 {
    use std::time::{Duration, Instant};
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut m = miner::Miner::new(cfg.clone(), tx, Box::new(|_| {}));
    m.attach_prebuilt(cache.clone(), ds.clone(), key);
    m.set_job(miner::Job { id: "bench".into(), blob: vec![0u8; 76], target: 0 });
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
    let mut cfg = miner_cfg(a);
    let key = b"tune key";
    let cache = Arc::new(Cache::new(key, false).unwrap());
    let ds = Arc::new(Dataset::new(cfg.large_pages).unwrap());
    let t0 = std::time::Instant::now();
    let all: Vec<usize> = (0..miner::cpu_order().len().max(1)).collect();
    ds.build(&cache, all.len(), &miner::cpu_order());
    println!("dataset built in {:.1} s ({} pages)", t0.elapsed().as_secs_f64(), if ds.mem.large { "large" } else { "4 KiB" });
    let order = miner::cpu_order();
    if what == "jit" {
        cfg.threads = 1;
        cfg.cpus = vec![order[0]];
        let secs = a.num("seconds").unwrap_or(2) as f64;
        let base = cfg.clone();
        let mut rows: Vec<(String, f64)> = vec![];
        let d = jit::Opts::default();
        let variants: Vec<(String, miner::Config)> = {
            let mut v = vec![("default (swap=3 movs, mxcsr skip, prefetch T0, W^X)".to_string(), base.clone())];
            let mut c = base.clone(); c.opts.swap_movs = false; v.push(("ISWAP_R as xchg".into(), c));
            let mut c = base.clone(); c.opts.mxcsr_skip = false; v.push(("CFROUND always ldmxcsr".into(), c));
            for (p, n) in [(0u8, "no dataset prefetch"), (2, "prefetchnta"), (3, "prefetcht1")] { let mut c = base.clone(); c.opts.prefetch = p; v.push((n.into(), c)); }
            let mut c = base.clone(); c.wx = false; v.push(("RWX buffer (no W^X flips)".into(), c));
            let mut c = base.clone(); c.large_scratch = true; v.push(("large-page scratchpad (falls back to 4 KiB without the privilege)".into(), c));
            let mut c = base.clone(); c.ways = 2; v.push(("2 hashes interleaved per thread".into(), c));
            v
        };
        let _ = d;
        // two passes, interleaved, to average out drift
        for pass in 0..2 {
            for (i, (n, c)) in variants.iter().enumerate() {
                let hr = measure(c, &cache, &ds, key, 0.5, secs);
                if pass == 0 { rows.push((n.clone(), hr)); } else { rows[i].1 = (rows[i].1 + hr) / 2.0; }
            }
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
        for (n, h) in &rows { println!("{:<58} {:>8.2} H/s  ({:+.1}% vs default)", n, h, (h / b - 1.0) * 100.0); }
    } else {
        let phys = miner::physical_cores();
        let reserve = a.num("reserve-cores").unwrap_or(1);
        let logical = order.len();
        let secs = a.num("seconds").unwrap_or(4) as f64;
        let mut cands = vec![phys.saturating_sub(reserve).max(1), phys, logical.saturating_sub(reserve).max(1)];
        cands.sort(); cands.dedup();
        let mut best = (0usize, 1usize, 0.0f64);
        for c in cands {
            for ways in [1usize, 2] {
                let mut cc = cfg.clone();
                cc.threads = c;
                cc.ways = ways;
                cc.cpus = order.iter().cloned().cycle().take(c).collect();
                let hr = measure(&cc, &cache, &ds, key, 1.5, secs);
                println!("{} threads x {} way: {:.1} H/s", c, ways, hr);
                if hr > best.2 * 1.02 { best = (c, ways, hr); }
            }
        }
        println!("best: {} threads x {} way ({:.1} H/s) -> written to hartii-rx.tune", best.0, best.1, best.2);
        let _ = std::fs::write("hartii-rx.tune", format!("threads={}\nways={}\n", best.0, best.1));
    }
    0
}

fn fmt_hr(x: f64) -> String { if x >= 100.0 { format!("{:.0}", x) } else { format!("{:.2}", x) } }

fn cmd_bench(a: &Args) -> i32 {
    use std::time::{Duration, Instant};
    if !aes::has_aesni() { eprintln!("AES-NI/SSE4.1 required"); return 2; }
    let cfg = miner_cfg(a);
    let topo = mem::cpu_topology();
    println!("hartii-rx {} bench: {} logical CPUs, {} physical cores, threads {}, pin order {:?}", VERSION, topo.len().max(1), miner::physical_cores(), cfg.threads, cfg.cpus);
    let key = b"bench key";
    let t0 = Instant::now();
    let cache = Arc::new(Cache::new(key, false).unwrap());
    println!("cache fill (Argon2d, 1 thread, AVX2) + superscalar programs + JIT: {:.2} s", t0.elapsed().as_secs_f64());
    let mut it = [0u64; 8];
    let t1 = Instant::now();
    for i in 0..20000u64 { cache.item(i * 7, &mut it); }
    let us = t1.elapsed().as_secs_f64() / 20000.0 * 1e6;
    println!("dataset item: {:.2} us/item/thread (JIT) -> full dataset ~ {:.1} s on {} threads", us, us * 34078718.0 / 1e6 / cfg.threads as f64, cfg.threads);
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
    m.set_job(miner::Job { id: "bench".into(), blob, target: 0 });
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
            m1.set_job(miner::Job { id: "bench".into(), blob: vec![0u8; 76], target: 0 });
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

fn cmd_mine(a: &Args) -> i32 {
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::{Duration, Instant};
    if !aes::has_aesni() { eprintln!("AES-NI/SSE4.1 required"); return 2; }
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
    let (host, port) = match pool.rsplit_once(':') { Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(0)), None => (pool.clone(), 0) };
    if port == 0 { eprintln!("--pool must be host:port"); return 2; }
    let login = match a.get("diff") { Some(d) => format!("{}+{}", wallet, d), None => wallet.clone() };
    let pass = a.get("worker").cloned().unwrap_or_else(|| "hartii".into());
    let minutes = a.num("minutes").unwrap_or(0) as u64;
    let http_port = a.num("http-port").map(|p| p as u16);
    let cfg = miner_cfg(a);
    let started = Instant::now();
    let log = move |s: &str| println!("[{:>6.0}s] {}", started.elapsed().as_secs_f64(), s);
    let mode_str = if cfg.light { "light" } else { "full" };
    log(&format!("hartii-rx {}: {} mode, {} threads, pool {}:{}", VERSION, mode_str, cfg.threads, host, port));

    let snap_state = Arc::new(std::sync::Mutex::new(status::Snapshot {
        version: VERSION,
        mode: mode_str,
        pool: format!("{}:{}", host, port),
        connected: false,
        uptime_sec: 0,
        threads: cfg.threads,
        active_workers: cfg.threads,
        hashrate: 0.0,
        total_hashes: 0,
        accepted: 0,
        rejected: 0,
        height: 0,
        difficulty: 0.0,
        large_pages: false,
        reconnects: 0,
    }));
    if let Some(hp) = http_port {
        match status::spawn(hp, snap_state.clone()) {
            Ok(()) => log(&format!("http status API listening on http://127.0.0.1:{}/status", hp)),
            Err(e) => { eprintln!("{}", e); return 2; }
        }
    }

    let (sh_tx, sh_rx) = channel();
    let mut m = miner::Miner::new(cfg.clone(), sh_tx, Box::new(move |s| println!("[{:>6.0}s] {}", started.elapsed().as_secs_f64(), s)));
    let (mut acc, mut rej, mut reconnects) = (0u32, 0u32, 0u32);
    let mut backoff_sec = 2u64;
    let mut gov = miner::Governor::new(cfg.threads);
    let mut last_status = Instant::now();
    let mut last_hashes = (0u64, Instant::now());

    'outer: loop {
        if minutes > 0 && started.elapsed() > Duration::from_secs(minutes * 60) {
            log("time limit reached, stopping");
            m.stop();
            return 0;
        }
        let (ev_tx, ev_rx) = channel();
        let mut st = match stratum::Stratum::connect(&host, port, &login, &pass, ev_tx) {
            Ok(s) => {
                backoff_sec = 2;
                s
            }
            Err(e) => {
                if let Ok(mut g) = snap_state.lock() { g.connected = false; g.uptime_sec = started.elapsed().as_secs(); }
                log(&format!("pool error: {} (reconnecting in {} s)", e, backoff_sec));
                std::thread::sleep(Duration::from_secs(backoff_sec));
                backoff_sec = (backoff_sec * 2).min(60);
                reconnects += 1;
                continue;
            }
        };
        if let Ok(mut g) = snap_state.lock() { g.connected = true; g.reconnects = reconnects; }
        log("logged in");
        let mut cur_job = String::new();
        let mut diff = 0.0f64;
        let mut height = 0u64;
        let mut pending = std::collections::HashSet::new();
        let mut last_keep = Instant::now();

        loop {
            match ev_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(stratum::Event::Job(j)) => {
                    if j.seed.is_empty() { log("pool error: pool sent no seed_hash"); continue; }
                    if let Err(e) = m.set_seed(&j.seed) { eprintln!("{}", e); m.stop(); return 1; }
                    cur_job = j.job_id.clone();
                    diff = j.difficulty;
                    if j.height > 0 { height = j.height; }
                    m.set_job(miner::Job { id: j.job_id, blob: j.blob, target: j.target });
                    if let Ok(mut g) = snap_state.lock() {
                        g.height = height;
                        g.difficulty = diff;
                    }
                }
                Ok(stratum::Event::Reply(id, ok, err)) => {
                    if pending.remove(&id) {
                        if ok { acc += 1; log(&format!("share ACCEPTED ({} accepted / {} rejected)", acc, rej)); }
                        else { rej += 1; log(&format!("share REJECTED {}", err)); }
                    }
                }
                Ok(stratum::Event::Closed(why)) => {
                    if let Ok(mut g) = snap_state.lock() { g.connected = false; }
                    log(&format!("pool connection lost ({}), reconnecting in {} s", why, backoff_sec));
                    st.close();
                    std::thread::sleep(Duration::from_secs(backoff_sec));
                    backoff_sec = (backoff_sec * 2).min(60);
                    reconnects += 1;
                    continue 'outer;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    if let Ok(mut g) = snap_state.lock() { g.connected = false; }
                    log(&format!("pool connection lost (reader exited), reconnecting in {} s", backoff_sec));
                    st.close();
                    std::thread::sleep(Duration::from_secs(backoff_sec));
                    backoff_sec = (backoff_sec * 2).min(60);
                    reconnects += 1;
                    continue 'outer;
                }
            }
            while let Ok(s) = sh_rx.try_recv() {
                if s.job_id != cur_job { continue; }
                log(&format!("share found (nonce {}), submitting", vectors::hex(&s.nonce.to_le_bytes())));
                match st.submit(&s.job_id, s.nonce, &s.result) { Ok(id) => { pending.insert(id); } Err(e) => { log(&format!("submit failed: {}", e)); } }
            }
            if last_keep.elapsed() > Duration::from_secs(30) { st.keepalive(); last_keep = Instant::now(); }
            if last_status.elapsed() > Duration::from_secs(15) {
                let h = m.total_hashes();
                let now = Instant::now();
                let hr = (h - last_hashes.0) as f64 / (now - last_hashes.1).as_secs_f64();
                last_hashes = (h, now);
                last_status = now;
                if !a.has("no-governor") {
                    let want = gov.update(hr);
                    if want != m.active() { log(&format!("governor: {} active workers (hashrate window {} H/s)", want, fmt_hr(hr))); m.set_active(want); }
                }
                if let Ok(mut g) = snap_state.lock() {
                    g.uptime_sec = started.elapsed().as_secs();
                    g.active_workers = m.active();
                    g.hashrate = hr;
                    g.total_hashes = h;
                    g.accepted = acc;
                    g.rejected = rej;
                    g.height = height;
                    g.difficulty = diff;
                    g.reconnects = reconnects;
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

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.iter().any(|x| x == "--version" || x == "-V") {
        println!("hartii-rx {}", VERSION);
        std::process::exit(0);
    }
    let a = Args::parse(&argv);
    let code = match a.cmd.as_str() {
        "test" => cmd_test(&argv[1..]),
        "diff" => diff::cmd_diff(&argv[1..]),
        "bench" => cmd_bench(&a),
        "mine" => cmd_mine(&a),
        "tune" => cmd_tune(&a, argv.get(1).map(|s| s.as_str()).unwrap_or("jit")),
        _ => {
            println!("hartii-rx {} (pure-Rust Monero RandomX rx/0 miner, x86-64 JIT)\n  hartii-rx test [--interp-only]\n  hartii-rx diff [--cases N] [--iters N]\n  hartii-rx bench [--full] [--threads N] [--seconds S] [--per-core] [--light]\n  hartii-rx tune [jit|threads]\n  hartii-rx mine --pool host:port --wallet <addr> [--threads auto|N] [--minutes M] [--diff D] [--light] [--worker NAME] [--http-port PORT]\n  flags: --cpus 0,2,4 --no-pin --no-large-pages --no-governor --priority below --ways 1|2 --rwx --version", VERSION);
            0
        }
    };
    std::process::exit(code);
}
