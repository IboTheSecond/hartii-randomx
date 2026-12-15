//! Mining engine: shared cache/dataset, one pinned worker thread per core, nonce partitioning, job switching.
use crate::dataset::{Cache, Dataset};
use crate::mem;
use crate::vm::{Engine, Vm, Vm2};
use crate::jit::Opts;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

pub const NONCE_OFFSET: usize = 39;

pub struct Job {
    pub id: String,
    pub blob: Vec<u8>,
    pub target: u64,
}

pub struct Share {
    pub job_id: String,
    pub nonce: u32,
    pub result: [u8; 32],
}

/// One cache line per counter: no false sharing between workers.
#[repr(align(64))]
pub struct Counter(pub AtomicU64);

#[derive(Clone)]
pub struct Config {
    /// hashes interleaved per thread (1 or 2)
    pub ways: usize,
    pub opts: Opts,
    pub below_normal: bool,
    pub large_scratch: bool,
    pub threads: usize,
    pub light: bool,
    pub large_pages: bool,
    pub wx: bool,
    /// logical CPU indices, worker k is pinned to cpus[k] (empty = no pinning)
    pub cpus: Vec<usize>,
}

pub struct Shared {
    gen: AtomicU64,
    job: Mutex<Option<Arc<Job>>>,
    stop: AtomicBool,
    pub counters: Vec<Counter>,
    /// number of workers allowed to hash (the governor parks the highest-numbered ones)
    pub active: AtomicUsize,
}

pub struct Miner {
    pub cfg: Config,
    pub shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
    cache: Option<Arc<Cache>>,
    dataset: Option<Arc<Dataset>>,
    seed: Vec<u8>,
    tx: Sender<Share>,
    nonce_base: u32,
    pub log: Box<dyn Fn(&str) + Send>,
}

/// Preferred CPU order: one logical CPU per core (performance cores first), then SMT siblings the same way.
pub fn cpu_order() -> Vec<usize> {
    let topo = mem::cpu_topology();
    if topo.is_empty() {
        return (0..std::thread::available_parallelism().map(|x| x.get()).unwrap_or(1).min(64)).collect();
    }
    let mut cores: Vec<usize> = topo.iter().map(|c| c.core).collect();
    cores.sort();
    cores.dedup();
    cores.sort_by_key(|&c| {
        let first = topo.iter().find(|x| x.core == c).unwrap();
        (std::cmp::Reverse(first.eff_class), c)
    });
    let mut first = vec![];
    let mut second = vec![];
    for c in cores {
        let mut l: Vec<usize> = topo.iter().filter(|x| x.core == c).map(|x| x.cpu).collect();
        l.sort();
        first.push(l[0]);
        second.extend_from_slice(&l[1..]);
    }
    first.extend(second);
    first
}

pub fn physical_cores() -> usize {
    let topo = mem::cpu_topology();
    if topo.is_empty() {
        return std::thread::available_parallelism().map(|x| x.get()).unwrap_or(2).max(2) / 2;
    }
    let mut cores: Vec<usize> = topo.iter().map(|c| c.core).collect();
    cores.sort();
    cores.dedup();
    cores.len()
}

impl Miner {
    pub fn new(cfg: Config, tx: Sender<Share>, log: Box<dyn Fn(&str) + Send>) -> Miner {
        let shared = Arc::new(Shared {
            gen: AtomicU64::new(0),
            job: Mutex::new(None),
            stop: AtomicBool::new(false),
            counters: (0..cfg.threads).map(|_| Counter(AtomicU64::new(0))).collect(),
            active: AtomicUsize::new(cfg.threads),
        });
        let nonce_base = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u32).unwrap_or(0)).wrapping_mul(2654435761);
        Miner { cfg, shared, workers: vec![], cache: None, dataset: None, seed: vec![], tx, nonce_base, log }
    }

    fn stop_workers(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
        self.shared.stop.store(false, Ordering::SeqCst);
    }

    /// Build the cache (and dataset) for a seed, then (re)start the workers. Blocks while building.
    pub fn set_seed(&mut self, seed: &[u8]) -> Result<(), String> {
        if seed == self.seed.as_slice() && !self.workers.is_empty() {
            return Ok(());
        }
        self.stop_workers();
        *self.shared.job.lock().unwrap() = None;
        self.dataset = None;
        self.cache = None;
        let t0 = Instant::now();
        let cache = Arc::new(Cache::new(seed, false)?);
        (self.log)(&format!("cache ready in {:.2} s", t0.elapsed().as_secs_f64()));
        if !self.cfg.light {
            let t1 = Instant::now();
            let ds = Dataset::new(self.cfg.large_pages)?;
            let large = ds.mem.large;
            ds.build(&cache, self.cfg.threads, &self.cfg.cpus);
            (self.log)(&format!("dataset ready in {:.1} s ({} threads, {} pages)", t1.elapsed().as_secs_f64(), self.cfg.threads, if large { "large" } else { "4 KiB" }));
            self.dataset = Some(Arc::new(ds));
        }
        self.cache = Some(cache);
        self.seed = seed.to_vec();
        self.spawn_workers()
    }

    fn spawn_workers(&mut self) -> Result<(), String> {
        let n = self.cfg.threads;
        let ready = Arc::new(AtomicU64::new(0));
        for t in 0..n {
            let shared = self.shared.clone();
            let tx = self.tx.clone();
            let cache = self.cache.clone();
            let dataset = self.dataset.clone();
            let cpu = self.cfg.cpus.get(t).copied();
            let wx = self.cfg.wx;
            let opts = self.cfg.opts;
            let below = self.cfg.below_normal;
            let large_scratch = self.cfg.large_scratch;
            let ways = self.cfg.ways;
            let base = self.nonce_base;
            let ready = ready.clone();
            let h = std::thread::Builder::new().name(format!("rx-{}", t)).spawn(move || {
                if let Some(c) = cpu {
                    mem::pin_current_thread(c);
                }
                if below {
                    mem::set_thread_below_normal();
                }
                if ways == 2 && dataset.is_some() {
                    match Vm2::new(dataset.as_ref().unwrap().ptr(), wx, opts, large_scratch) {
                        Ok(mut vm2) => { ready.fetch_add(1, Ordering::SeqCst); worker_loop2(&mut vm2, &shared, &tx, t, n, base); }
                        Err(e) => { eprintln!("worker {} cannot start: {}", t, e); ready.fetch_add(1, Ordering::SeqCst); }
                    }
                    return;
                }
                let vm_res = match &dataset {
                    Some(ds) => Vm::with_opts(Engine::Jit, Some(ds.ptr()), None, wx, opts, large_scratch),
                    None => Vm::with_opts(Engine::Interp, None, cache.clone(), wx, opts, large_scratch),
                };
                let mut vm = match vm_res {
                    Ok(v) => v,
                    Err(e) => { eprintln!("worker {} cannot start: {}", t, e); ready.fetch_add(1, Ordering::SeqCst); return; }
                };
                ready.fetch_add(1, Ordering::SeqCst);
                worker_loop(&mut vm, &shared, &tx, t, n, base);
                let _keep = (&dataset, &cache);
            }).map_err(|e| e.to_string())?;
            self.workers.push(h);
        }
        while ready.load(Ordering::SeqCst) < n as u64 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Ok(())
    }

    /// Use an already built cache and dataset (benchmarking single workers without rebuilding).
    pub fn attach_prebuilt(&mut self, cache: Arc<Cache>, ds: Arc<Dataset>, seed: &[u8]) {
        self.cache = Some(cache);
        self.dataset = Some(ds);
        self.seed = seed.to_vec();
        self.spawn_workers().unwrap();
    }

    pub fn prebuilt(&self) -> Option<(Arc<Cache>, Arc<Dataset>)> {
        Some((self.cache.clone()?, self.dataset.clone()?))
    }

    pub fn set_job(&self, job: Job) {
        *self.shared.job.lock().unwrap() = Some(Arc::new(job));
        self.shared.gen.fetch_add(1, Ordering::SeqCst);
    }
    pub fn set_active(&self, n: usize) {
        self.shared.active.store(n.clamp(1, self.cfg.threads), Ordering::Relaxed);
    }
    pub fn active(&self) -> usize {
        self.shared.active.load(Ordering::Relaxed)
    }
    pub fn clear_job(&self) {
        *self.shared.job.lock().unwrap() = None;
        self.shared.gen.fetch_add(1, Ordering::SeqCst);
    }

    pub fn total_hashes(&self) -> u64 {
        self.shared.counters.iter().map(|c| c.0.load(Ordering::Relaxed)).sum()
    }

    pub fn stop(&mut self) {
        self.stop_workers();
    }
}

fn worker_loop2(vm: &mut Vm2, shared: &Shared, tx: &Sender<Share>, t: usize, n: usize, base: u32) {
    let mut seen_gen = u64::MAX;
    let mut job: Option<Arc<Job>> = None;
    let mut blob: Vec<u8> = vec![];
    let mut nonce = base.wrapping_add(t as u32);
    while !shared.stop.load(Ordering::Relaxed) {
        if t >= shared.active.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        }
        let g = shared.gen.load(Ordering::Acquire);
        if g != seen_gen {
            job = shared.job.lock().unwrap().clone();
            seen_gen = g;
            if let Some(j) = &job { blob = j.blob.clone(); nonce = base.wrapping_add(t as u32); }
        }
        let j = match &job {
            Some(j) if blob.len() >= NONCE_OFFSET + 4 => j.clone(),
            _ => { std::thread::sleep(std::time::Duration::from_millis(20)); continue; }
        };
        let mut blob2 = blob.clone();
        let n2 = nonce.wrapping_add(n as u32);
        blob[NONCE_OFFSET..NONCE_OFFSET + 4].copy_from_slice(&nonce.to_le_bytes());
        blob2[NONCE_OFFSET..NONCE_OFFSET + 4].copy_from_slice(&n2.to_le_bytes());
        let hs = vm.hash2([&blob, &blob2]);
        shared.counters[t].0.fetch_add(2, Ordering::Relaxed);
        for (h, nn) in hs.iter().zip([nonce, n2]) {
            if u64::from_le_bytes(h[24..32].try_into().unwrap()) < j.target {
                let _ = tx.send(Share { job_id: j.id.clone(), nonce: nn, result: *h });
            }
        }
        nonce = nonce.wrapping_add(2 * n as u32);
    }
}

fn worker_loop(vm: &mut Vm, shared: &Shared, tx: &Sender<Share>, t: usize, n: usize, base: u32) {
    let mut seen_gen = u64::MAX;
    let mut job: Option<Arc<Job>> = None;
    let mut blob: Vec<u8> = vec![];
    let mut nonce = base.wrapping_add(t as u32);
    while !shared.stop.load(Ordering::Relaxed) {
        if t >= shared.active.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        }
        let g = shared.gen.load(Ordering::Acquire);
        if g != seen_gen {
            job = shared.job.lock().unwrap().clone();
            seen_gen = g;
            if let Some(j) = &job {
                blob = j.blob.clone();
                nonce = base.wrapping_add(t as u32);
            }
        }
        let j = match &job {
            Some(j) if blob.len() >= NONCE_OFFSET + 4 => j.clone(),
            _ => { std::thread::sleep(std::time::Duration::from_millis(20)); continue; }
        };
        blob[NONCE_OFFSET..NONCE_OFFSET + 4].copy_from_slice(&nonce.to_le_bytes());
        let h = vm.hash(&blob);
        shared.counters[t].0.fetch_add(1, Ordering::Relaxed);
        if u64::from_le_bytes(h[24..32].try_into().unwrap()) < j.target {
            let _ = tx.send(Share { job_id: j.id.clone(), nonce, result: h });
        }
        nonce = nonce.wrapping_add(n as u32);
    }
}

/// Thermal / contention governor: parks the last (E-core) workers when the hashrate sags for several windows
/// and probes the parked ones again later, keeping a change only if it helps (hysteresis, no flapping).
pub struct Governor {
    pub max: usize,
    pub active: usize,
    best: Vec<f64>,
    low: u32,
    cooldown: u32,
    since_probe: u32,
    probe_prev: Option<(usize, f64)>,
}

impl Governor {
    pub fn new(max: usize) -> Governor {
        Governor { max, active: max, best: vec![0.0; max + 1], low: 0, cooldown: 2, since_probe: 0, probe_prev: None }
    }
    /// Feed one hashrate window; returns the active worker count to use from now on.
    pub fn update(&mut self, hr: f64) -> usize {
        if self.cooldown > 0 {
            self.cooldown -= 1;
            if self.cooldown == 0 {
                if let Some((prev, prev_hr)) = self.probe_prev.take() {
                    if hr < prev_hr * 1.03 {
                        self.active = prev; // the extra worker did not pay for itself
                        self.cooldown = 3;
                        self.since_probe = 0;
                    }
                }
            }
            return self.active;
        }
        let b = &mut self.best[self.active];
        if hr > *b { *b = hr; }
        if hr < *b * 0.85 { self.low += 1; } else { self.low = 0; }
        if self.low >= 3 && self.active > 1 {
            self.active -= 1;
            self.low = 0;
            self.cooldown = 2;
            self.since_probe = 0;
            self.best[self.active] = 0.0;
        } else {
            self.since_probe += 1;
            if self.since_probe >= 20 && self.active < self.max {
                self.probe_prev = Some((self.active, hr));
                self.active += 1;
                self.cooldown = 2;
                self.since_probe = 0;
                self.best[self.active] = 0.0;
            }
        }
        self.active
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn governor_parks_on_sag_and_keeps_steady() {
        let mut g = Governor::new(4);
        for _ in 0..10 { assert_eq!(g.update(1000.0), 4); }
        let mut n = 4;
        for _ in 0..6 { n = g.update(600.0); }
        assert_eq!(n, 3, "sag must park one worker");
    }
    #[test]
    fn governor_reverts_a_useless_probe() {
        let mut g = Governor::new(2);
        g.active = 1;
        let mut seen2 = false;
        let mut last = 1;
        for _ in 0..40 { last = g.update(500.0); if last == 2 { seen2 = true; } }
        assert!(seen2, "it must probe");
        assert_eq!(last, 1, "no gain: reverted");
    }
}
