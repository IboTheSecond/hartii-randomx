mod aes;
mod argon2;
mod asm;
mod blake2b;
mod dataset;
mod diff;
mod jit;
mod mem;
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(|s| s.as_str()) {
        Some("test") => cmd_test(&args[1..]),
        Some("diff") => diff::cmd_diff(&args[1..]),
        _ => { println!("hartii-rx 0.1.0: test | bench | mine"); 0 }
    };
    std::process::exit(code);
}
