//! Cache (256 MiB Argon2d) and the 2 GiB dataset, with multithreaded dataset construction.
use crate::argon2;
use crate::jit::{build_item_jit, ItemJit};
use crate::mem::{self, Region};
use crate::superscalar::{build_programs, SsProgram};
use std::sync::atomic::{AtomicU64, Ordering};

pub const DATASET_ITEMS: u64 = (2147483648 + 33554368) / 64; // 34078719 items (0..=34078718)
pub const DATASET_BYTES: usize = DATASET_ITEMS as usize * 64;

pub struct Cache {
    pub mem: Region,
    pub key: Vec<u8>,
    pub progs: Vec<SsProgram>,
    pub item_jit: ItemJit,
}

impl Cache {
    pub fn new(key: &[u8], large: bool) -> Result<Cache, String> {
        let mem = Region::new(argon2::CACHE_BYTES, large).ok_or("cannot allocate the 256 MiB cache")?;
        let words = unsafe { std::slice::from_raw_parts_mut(mem.as_u64(), argon2::BLOCKS * 128) };
        argon2::fill_cache(key, words, false);
        let progs = build_programs(key);
        let item_jit = build_item_jit(&progs).ok_or("cannot allocate executable memory")?;
        Ok(Cache { mem, key: key.to_vec(), progs, item_jit })
    }
    /// Cache words for tests.
    pub fn words(&self) -> &[u64] {
        unsafe { std::slice::from_raw_parts(self.mem.as_u64(), argon2::BLOCKS * 128) }
    }
    /// Compute dataset item `i` into `out` (64 bytes).
    pub fn item(&self, i: u64, out: &mut [u64; 8]) {
        unsafe { (self.item_jit.func)(self.mem.ptr(), out.as_mut_ptr() as *mut u8, i, 1) }
    }
}

pub struct Dataset {
    pub mem: Region,
}

impl Dataset {
    pub fn new(large: bool) -> Result<Dataset, String> {
        let mem = Region::new(DATASET_BYTES, large).ok_or("cannot allocate the 2.1 GiB dataset")?;
        Ok(Dataset { mem })
    }
    pub fn ptr(&self) -> *const u8 {
        self.mem.ptr()
    }
    pub fn item(&self, i: u64) -> &[u64] {
        assert!(i < DATASET_ITEMS, "dataset item index out of range");
        unsafe { std::slice::from_raw_parts((self.mem.ptr() as *const u64).add(i as usize * 8), 8) }
    }
    /// Build with `threads` threads. `cpus` (optional) gives logical CPU indices to pin worker k to.
    pub fn build(&mut self, cache: &Cache, threads: usize, cpus: &[usize]) {
        let next = AtomicU64::new(0);
        const CHUNK: u64 = 1 << 14;
        let base = self.mem.ptr() as usize;
        std::thread::scope(|s| {
            for t in 0..threads.max(1) {
                let next = &next;
                let cpu = cpus.get(t).copied();
                s.spawn(move || {
                    if let Some(c) = cpu {
                        mem::pin_current_thread(c);
                    }
                    loop {
                        let start = next.fetch_add(CHUNK, Ordering::Relaxed);
                        if start >= DATASET_ITEMS {
                            break;
                        }
                        let n = CHUNK.min(DATASET_ITEMS - start);
                        unsafe { (cache.item_jit.func)(cache.mem.ptr(), (base as *mut u8).add(start as usize * 64), start, n) };
                    }
                });
            }
        });
        self.mem.refresh_large_pages();
    }
}
