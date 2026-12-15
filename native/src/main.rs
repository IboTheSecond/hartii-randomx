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
mod stratum;
mod superscalar;
mod vectors;
mod vm;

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
                if ["tls", "full", "light", "solo", "no-large-pages", "rwx", "interp-only", "per-core"].contains(&k) {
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

fn miner_cfg(a: &Args) -> miner::Config {
    let order = miner::cpu_order();
    let threads = a.num("threads").unwrap_or_else(miner::physical_cores).max(1);
    let cpus: Vec<usize> = if let Some(l) = a.get("cpus") {
        l.split(',').filter_map(|x| x.trim().parse().ok()).collect()
    } else if a.has("no-pin") {
        vec![]
    } else {
        order.iter().cloned().cycle().take(threads).collect()
    };
    miner::Config { threads, light: a.has("light"), large_pages: !a.has("no-large-pages"), wx: !a.has("rwx"), cpus }
}

fn fmt_hr(x: f64) -> String { if x >= 100.0 { format!("{:.0}", x) } else { format!("{:.2}", x) } }

fn cmd_bench(a: &Args) -> i32 {
    use std::time::{Duration, Instant};
    if !aes::has_aesni() { eprintln!("AES-NI/SSE4.1 required"); return 2; }
    let cfg = miner_cfg(a);
    let topo = mem::cpu_topology();
    println!("hartii-rx 0.1.0 bench: {} logical CPUs, {} physical cores, threads {}, pin order {:?}", topo.len().max(1), miner::physical_cores(), cfg.threads, cfg.cpus);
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
        eprintln!("this native build speaks plain TCP only (std has no TLS and the crate takes no dependencies). Use a non-TLS pool port, or the JS CLI with --tls.");
        return 2;
    }
    let (host, port) = match pool.rsplit_once(':') { Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(0)), None => (pool.clone(), 0) };
    if port == 0 { eprintln!("--pool must be host:port"); return 2; }
    let login = match a.get("diff") { Some(d) => format!("{}+{}", wallet, d), None => wallet.clone() };
    let pass = a.get("worker").cloned().unwrap_or_else(|| "hartii".into());
    let minutes = a.num("minutes").unwrap_or(0) as u64;
    let cfg = miner_cfg(a);
    let started = Instant::now();
    let log = move |s: &str| println!("[{:>6.0}s] {}", started.elapsed().as_secs_f64(), s);
    log(&format!("hartii-rx 0.1.0: {} mode, {} threads, pool {}:{}", if cfg.light { "light" } else { "full" }, cfg.threads, host, port));
    let (ev_tx, ev_rx) = channel();
    let (sh_tx, sh_rx) = channel();
    let mut st = match stratum::Stratum::connect(&host, port, &login, &pass, ev_tx) { Ok(s) => s, Err(e) => { eprintln!("{}", e); return 1; } };
    log("logged in");
    let mut m = miner::Miner::new(cfg.clone(), sh_tx, Box::new(move |s| println!("[{:>6.0}s] {}", started.elapsed().as_secs_f64(), s)));
    let mut cur_job = String::new();
    let mut diff = 0.0f64;
    let (mut acc, mut rej) = (0u32, 0u32);
    let mut pending = std::collections::HashSet::new();
    let mut last_status = Instant::now();
    let mut last_keep = Instant::now();
    let mut last_hashes = (0u64, Instant::now());
    loop {
        match ev_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(stratum::Event::Job(j)) => {
                if j.seed.is_empty() { eprintln!("pool sent no seed_hash"); return 1; }
                if let Err(e) = m.set_seed(&j.seed) { eprintln!("{}", e); return 1; }
                cur_job = j.job_id.clone();
                diff = j.difficulty;
                m.set_job(miner::Job { id: j.job_id, blob: j.blob, target: j.target });
            }
            Ok(stratum::Event::Reply(id, ok, err)) => {
                if pending.remove(&id) {
                    if ok { acc += 1; log(&format!("share ACCEPTED ({} accepted / {} rejected)", acc, rej)); }
                    else { rej += 1; log(&format!("share REJECTED {}", err)); }
                }
            }
            Ok(stratum::Event::Closed(why)) => { log(&format!("pool connection lost ({}), exiting", why)); m.stop(); return 1; }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {}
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
            let eta = if hr > 0.0 && diff > 0.0 { format!(" | ~{} s/share expected at diff {}", fmt_hr(diff / hr), fmt_hr(diff)) } else { String::new() };
            log(&format!("{} H/s | shares {} ok / {} rejected{}", fmt_hr(hr), acc, rej, eta));
        }
        if minutes > 0 && started.elapsed() > Duration::from_secs(minutes * 60) {
            log("time limit reached, stopping");
            m.stop();
            st.close();
            return 0;
        }
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let a = Args::parse(&argv);
    let code = match a.cmd.as_str() {
        "test" => cmd_test(&argv[1..]),
        "diff" => diff::cmd_diff(&argv[1..]),
        "bench" => cmd_bench(&a),
        "mine" => cmd_mine(&a),
        _ => {
            println!("hartii-rx 0.1.0 (native RandomX rx/0, x86-64 JIT)\n  hartii-rx test [--interp-only]\n  hartii-rx diff [--cases N] [--js-cases N] [--iters N] [--out FILE]\n  hartii-rx bench [--full] [--threads N] [--seconds S] [--per-core] [--light]\n  hartii-rx mine --pool host:port --wallet <addr> [--threads N] [--minutes M] [--diff D] [--light] [--worker NAME]\n  flags: --cpus 0,2,4 (explicit pinning) --no-pin --no-large-pages --rwx (keep JIT buffer RWX instead of W^X)");
            0
        }
    };
    std::process::exit(code);
}
