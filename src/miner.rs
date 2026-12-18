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
    pub session_gen: u64,
    pub id: String,
    pub blob: Vec<u8>,
    pub target: u64,
}

pub struct Share {
    pub session_gen: u64,
    pub job_id: String,
    pub nonce: u32,
    pub result: [u8; 32],
}

pub fn share_is_fresh(s: &Share, cur_session: u64, cur_job: &str) -> bool {
    !cur_job.is_empty() && s.session_gen == cur_session && s.job_id == cur_job
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VmInitFault {
    None,
    FailWays2,
    FailAll,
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
    pub vm_fault: VmInitFault,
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
    live_workers: usize,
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
        Miner { cfg, shared, workers: vec![], live_workers: 0, cache: None, dataset: None, seed: vec![], tx, nonce_base, log }
    }

    fn stop_workers(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
        self.live_workers = 0;
        self.shared.stop.store(false, Ordering::SeqCst);
    }

    /// Build the cache (and dataset, reusing existing 2 GiB memory across seed changes) then (re)start workers.
    pub fn set_seed(&mut self, seed: &[u8]) -> Result<(), String> {
        if seed == self.seed.as_slice() && !self.workers.is_empty() {
            return Ok(());
        }
        self.stop_workers();
        *self.shared.job.lock().unwrap() = None;
        self.cache = None;
        if self.cfg.light {
            self.dataset = None;
        }
        let t0 = Instant::now();
        let cache = Arc::new(Cache::new(seed, false)?);
        (self.log)(&format!("cache ready in {:.2} s", t0.elapsed().as_secs_f64()));
        if !self.cfg.light {
            let t1 = Instant::now();
            let (mut ds, reused) = match self.take_reusable_dataset() {
                Some(existing) => (existing, true),
                None => (Dataset::new(self.cfg.large_pages)?, false),
            };
            let all_cpus = cpu_order();
            let (build_threads, build_cpus): (usize, &[usize]) = if self.cfg.below_normal {
                (self.cfg.threads, &self.cfg.cpus)
            } else {
                let n = all_cpus.len().max(self.cfg.threads).max(1);
                (n, &all_cpus)
            };
            ds.build(&cache, build_threads, build_cpus);
            let large = ds.mem.large;
            let verb = if reused { "rebuilt (reused memory)" } else { "ready" };
            (self.log)(&format!(
                "dataset {} in {:.1} s ({} threads, {} pages)",
                verb,
                t1.elapsed().as_secs_f64(),
                build_threads,
                if large { "large" } else { "4 KiB" }
            ));
            self.dataset = Some(Arc::new(ds));
        }
        self.cache = Some(cache);
        self.seed = seed.to_vec();
        self.spawn_workers()
    }

    fn spawn_workers(&mut self) -> Result<(), String> {
        let n = self.cfg.threads.max(1);
        let ready = Arc::new(AtomicUsize::new(0));
        let started_ok = Arc::new(AtomicUsize::new(0));
        let fallbacks = Arc::new(AtomicUsize::new(0));
        let abort = Arc::new(AtomicBool::new(false));
        let first_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let fault = self.cfg.vm_fault;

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
            let started_ok = started_ok.clone();
            let fallbacks = fallbacks.clone();
            let abort_t = abort.clone();
            let first_err = first_err.clone();

            let h = match std::thread::Builder::new().name(format!("rx-{}", t)).spawn(move || {
                if let Some(c) = cpu {
                    mem::pin_current_thread(c);
                }
                if below {
                    mem::set_thread_below_normal();
                }
                if ways == 2 && dataset.is_some() {
                    let vm2_res = if fault != VmInitFault::None {
                        Err("injected 2-way VM init failure".to_string())
                    } else {
                        Vm2::new(dataset.as_ref().unwrap().ptr(), wx, opts, large_scratch)
                    };
                    match vm2_res {
                        Ok(mut vm2) => {
                            let rank = started_ok.fetch_add(1, Ordering::SeqCst);
                            ready.fetch_add(1, Ordering::SeqCst);
                            while ready.load(Ordering::Acquire) < n {
                                if abort_t.load(Ordering::Acquire) {
                                    return;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(1));
                            }
                            if abort_t.load(Ordering::Acquire) {
                                return;
                            }
                            let live_n = started_ok.load(Ordering::Acquire).max(1);
                            worker_loop2(&mut vm2, &shared, &tx, rank, live_n, base);
                            return;
                        }
                        Err(_) => {
                            // Fall through cleanly from ways=2 to ways=1 single-scratchpad VM!
                            fallbacks.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                let vm_res = if fault == VmInitFault::FailAll {
                    Err("injected total VM init failure".to_string())
                } else {
                    match &dataset {
                        Some(ds) => Vm::with_opts(Engine::Jit, Some(ds.ptr()), None, wx, opts, large_scratch),
                        None => Vm::with_opts(Engine::Interp, None, cache.clone(), wx, opts, large_scratch),
                    }
                };
                let mut vm = match vm_res {
                    Ok(v) => v,
                    Err(e) => {
                        if let Ok(mut g) = first_err.lock() {
                            if g.is_none() {
                                *g = Some(e);
                            }
                        }
                        ready.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                };
                let rank = started_ok.fetch_add(1, Ordering::SeqCst);
                ready.fetch_add(1, Ordering::SeqCst);
                while ready.load(Ordering::Acquire) < n {
                    if abort_t.load(Ordering::Acquire) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                if abort_t.load(Ordering::Acquire) {
                    return;
                }
                let live_n = started_ok.load(Ordering::Acquire).max(1);
                worker_loop(&mut vm, &shared, &tx, rank, live_n, base);
                let _keep = (&dataset, &cache);
            }) {
                Ok(h) => h,
                Err(e) => {
                    abort.store(true, Ordering::SeqCst);
                    self.stop_workers();
                    self.seed.clear();
                    return Err(format!("spawn worker rx-{}: {}", t, e));
                }
            };
            self.workers.push(h);
        }
        while ready.load(Ordering::SeqCst) < n {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let live_n = started_ok.load(Ordering::SeqCst);
        let fb = fallbacks.load(Ordering::Relaxed);
        if live_n == 0 {
            self.stop_workers();
            self.seed.clear();
            let why = first_err.lock().ok().and_then(|g| g.clone()).unwrap_or_else(|| "VM init failed".into());
            return Err(format!("no worker VM could start: {}", why));
        }
        if fb > 0 {
            (self.log)(&format!("note: {} worker(s) fell back from 2-way to 1-way VM", fb));
        }
        self.live_workers = live_n;
        self.shared.active.store(live_n, Ordering::SeqCst);
        if live_n < n {
            let why = first_err.lock().ok().and_then(|g| g.clone()).unwrap_or_else(|| "VM init failed".into());
            (self.log)(&format!("warning: only {}/{} workers started ({})", live_n, n, why));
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

    pub fn large_pages(&self) -> bool {
        self.dataset.as_ref().map_or(false, |d| d.mem.large)
    }

    pub fn take_reusable_dataset(&mut self) -> Option<Dataset> {
        self.dataset.take().and_then(|arc| Arc::try_unwrap(arc).ok())
    }

    pub fn set_job(&self, job: Job) {
        *self.shared.job.lock().unwrap() = Some(Arc::new(job));
        self.shared.gen.fetch_add(1, Ordering::SeqCst);
    }
    pub fn worker_count(&self) -> usize {
        self.live_workers
    }
    pub fn set_active(&self, n: usize) {
        let max = self.live_workers.max(1);
        self.shared.active.store(n.clamp(1, max), Ordering::Relaxed);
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

impl Drop for Miner {
    fn drop(&mut self) {
        self.stop_workers();
    }
}

fn worker_loop2(vm: &mut Vm2, shared: &Shared, tx: &Sender<Share>, t: usize, n: usize, base: u32) {
    let mut seen_gen = u64::MAX;
    let mut job: Option<Arc<Job>> = None;
    let mut blob: Vec<u8> = vec![];
    let mut blob2: Vec<u8> = vec![];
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
                blob.clone_from(&j.blob);
                blob2.clone_from(&blob);
                nonce = base.wrapping_add(t as u32);
            }
        }
        let j = match &job {
            Some(j) if blob.len() >= NONCE_OFFSET + 4 => j.clone(),
            _ => { std::thread::sleep(std::time::Duration::from_millis(20)); continue; }
        };
        let n2 = nonce.wrapping_add(n as u32);
        blob[NONCE_OFFSET..NONCE_OFFSET + 4].copy_from_slice(&nonce.to_le_bytes());
        blob2[NONCE_OFFSET..NONCE_OFFSET + 4].copy_from_slice(&n2.to_le_bytes());
        let hs = vm.hash2([&blob, &blob2]);
        shared.counters[t].0.fetch_add(2, Ordering::Relaxed);
        for (h, nn) in hs.iter().zip([nonce, n2]) {
            if u64::from_le_bytes(h[24..32].try_into().unwrap()) < j.target {
                let _ = tx.send(Share { session_gen: j.session_gen, job_id: j.id.clone(), nonce: nn, result: *h });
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
            let _ = tx.send(Share { session_gen: j.session_gen, job_id: j.id.clone(), nonce, result: h });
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

    fn test_cfg(light: bool, ways: usize, fault: VmInitFault) -> Config {
        Config {
            ways,
            opts: Opts::default(),
            below_normal: false,
            large_scratch: false,
            threads: 1,
            light,
            large_pages: false,
            wx: true,
            cpus: vec![],
            vm_fault: fault,
        }
    }

    #[test]
    fn stale_old_session_shares_are_rejected_on_job_id_reuse() {
        let old_share = Share { session_gen: 1, job_id: "1".into(), nonce: 42, result: [0u8; 32] };
        let new_share = Share { session_gen: 2, job_id: "1".into(), nonce: 99, result: [0u8; 32] };
        assert!(!share_is_fresh(&old_share, 2, "1"), "old-session share with reused job_id must be rejected");
        assert!(share_is_fresh(&new_share, 2, "1"), "current-session share must be accepted");
        assert!(!share_is_fresh(&new_share, 2, ""), "share when no job is active must be rejected");
    }

    #[test]
    fn dataset_region_is_reused_in_place_across_seed_changes() {
        // Test dataset pointer preservation across seed switches without building 34M items twice:
        // attach a prebuilt small-footprint or unbuilt Dataset, then invoke Miner's dataset-reuse helper!
        let ds1 = Dataset::new(false).expect("alloc dataset");
        let ptr1 = ds1.ptr() as usize;
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut m = Miner::new(test_cfg(false, 1, VmInitFault::None), tx, Box::new(|_| {}));
        m.dataset = Some(Arc::new(ds1));

        // Simulate stopping workers and taking dataset for rebuild on a new seed
        let taken = m.take_reusable_dataset();
        assert!(taken.is_some(), "Miner must reuse existing Dataset allocation across seed changes");
        let ds2 = taken.unwrap();
        assert_eq!(ds2.ptr() as usize, ptr1, "Dataset virtual base pointer must remain identical");
    }

    #[test]
    fn worker_vm_ways2_falls_back_to_ways1_and_total_failure_returns_err() {
        if !crate::aes::has_aesni() { return; }
        let cache = Arc::new(Cache::new(b"test key 000", false).unwrap());
        let ds = Arc::new(Dataset { mem: mem::Region::new(4096, false).unwrap() });

        // 1. ways=2 VM init failure must fall back cleanly to ways=1 instead of dying!
        let (tx1, _rx1) = std::sync::mpsc::channel();
        let mut m1 = Miner::new(test_cfg(false, 2, VmInitFault::FailWays2), tx1, Box::new(|_| {}));
        m1.cache = Some(cache.clone());
        m1.dataset = Some(ds.clone());
        let res1 = m1.spawn_workers();
        m1.stop();
        assert!(res1.is_ok(), "ways=2 failure must fall back to ways=1: {:?}", res1);

        // 2. Total VM init failure across all workers must return Err instead of staying alive at 0 H/s!
        let (tx2, _rx2) = std::sync::mpsc::channel();
        let mut m2 = Miner::new(test_cfg(false, 1, VmInitFault::FailAll), tx2, Box::new(|_| {}));
        m2.cache = Some(cache);
        m2.dataset = Some(ds);
        let res2 = m2.spawn_workers();
        m2.stop();
        assert!(res2.is_err(), "all workers failing VM init must return Err, not Ok");

        // 3. clear_job pauses workers so disconnected miners do not burn CPU on dead jobs
        let (tx3, _rx3) = std::sync::mpsc::channel();
        let mut m3 = Miner::new(test_cfg(true, 1, VmInitFault::None), tx3, Box::new(|_| {}));
        m3.cache = Some(Arc::new(Cache::new(b"test key 000", false).unwrap()));
        m3.spawn_workers().expect("start light worker");
        m3.set_job(Job { session_gen: 1, id: "j1".into(), blob: vec![7u8; 76], target: 0 });
        let t_wait = Instant::now();
        while m3.total_hashes() == 0 && t_wait.elapsed() < std::time::Duration::from_secs(3) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(m3.total_hashes() > 0, "worker must hash when job is active");
        let before_clear = m3.total_hashes();
        m3.clear_job();
        // Wait for at most one in-flight light hash to finish (on loaded 2-vCPU CI runners a light hash
        // can take 150-400ms), then confirm 0 further hashes for 250ms!
        let settle_deadline = Instant::now() + std::time::Duration::from_secs(2);
        let mut stable_at = m3.total_hashes();
        let mut stable_since = Instant::now();
        while Instant::now() < settle_deadline {
            std::thread::sleep(std::time::Duration::from_millis(25));
            let cur = m3.total_hashes();
            if cur != stable_at {
                stable_at = cur;
                stable_since = Instant::now();
            } else if stable_since.elapsed() >= std::time::Duration::from_millis(250) {
                break;
            }
        }
        assert!(
            stable_at <= before_clear + 1,
            "at most one in-flight hash may finish after clear_job() (before={before_clear}, after={stable_at})"
        );
        std::thread::sleep(std::time::Duration::from_millis(250));
        assert_eq!(m3.total_hashes(), stable_at, "workers must stay paused after clear_job()");
        m3.stop();
    }
}
