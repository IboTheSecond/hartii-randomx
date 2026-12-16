//! Aligned, zero-initialised large memory regions (Windows VirtualAlloc + SeLockMemoryPrivilege; Linux MAP_HUGETLB + 2 MiB THP madvise),
//! plus OS-level hybrid P/E-core CPU topology discovery, thread affinity pinning, and scheduler priority control (zero crates).
use std::ffi::c_void;

#[cfg(windows)]
pub mod sys {
    use std::ffi::c_void;
    extern "system" {
        pub fn VirtualAlloc(addr: *mut c_void, size: usize, alloc_type: u32, protect: u32) -> *mut c_void;
        pub fn VirtualFree(addr: *mut c_void, size: usize, free_type: u32) -> i32;
        pub fn VirtualProtect(addr: *mut c_void, size: usize, new_protect: u32, old: *mut u32) -> i32;
        pub fn GetLargePageMinimum() -> usize;
        pub fn GetCurrentThread() -> *mut c_void;
        pub fn GetCurrentProcess() -> *mut c_void;
        pub fn SetThreadAffinityMask(thread: *mut c_void, mask: usize) -> usize;
        pub fn SetPriorityClass(process: *mut c_void, class: u32) -> i32;
        pub fn SetThreadPriority(thread: *mut c_void, prio: i32) -> i32;
        pub fn GetLastError() -> u32;
        pub fn FlushInstructionCache(process: *mut c_void, base: *const c_void, size: usize) -> i32;
        pub fn GetLogicalProcessorInformationEx(rel: u32, buf: *mut u8, len: *mut u32) -> i32;
    }
    #[link(name = "advapi32")]
    extern "system" {
        pub fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
        pub fn LookupPrivilegeValueA(system: *const u8, name: *const u8, luid: *mut u64) -> i32;
        pub fn AdjustTokenPrivileges(token: *mut c_void, disable_all: i32, new_state: *const u8, buf_len: u32, prev: *mut u8, ret_len: *mut u32) -> i32;
        pub fn CloseHandle(h: *mut c_void) -> i32;
    }
    pub const MEM_COMMIT: u32 = 0x1000;
    pub const MEM_RESERVE: u32 = 0x2000;
    pub const MEM_RELEASE: u32 = 0x8000;
    pub const MEM_LARGE_PAGES: u32 = 0x2000_0000;
    pub const PAGE_READWRITE: u32 = 0x04;
    pub const PAGE_EXECUTE_READ: u32 = 0x20;
    pub const PAGE_EXECUTE_READWRITE: u32 = 0x40;
}

#[cfg(unix)]
pub mod unix {
    use std::ffi::c_void;
    extern "C" {
        pub fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, offset: isize) -> *mut c_void;
        pub fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
        pub fn munmap(addr: *mut c_void, len: usize) -> i32;
        pub fn madvise(addr: *mut c_void, len: usize, advice: i32) -> i32;
        pub fn nice(inc: i32) -> i32;
        #[cfg(target_os = "linux")]
        pub fn sched_setaffinity(pid: i32, cpusetsize: usize, mask: *const u64) -> i32;
    }
    pub const PROT_READ: i32 = 1;
    pub const PROT_WRITE: i32 = 2;
    pub const PROT_EXEC: i32 = 4;
    pub const MAP_PRIVATE: i32 = 0x02;
    #[cfg(target_os = "linux")]
    pub const MAP_ANON: i32 = 0x20;
    #[cfg(not(target_os = "linux"))]
    pub const MAP_ANON: i32 = 0x1000;
    #[cfg(target_os = "linux")]
    pub const MAP_HUGETLB: i32 = 0x40000;
    #[cfg(target_os = "linux")]
    pub const MADV_HUGEPAGE: i32 = 14;
    pub const MAP_FAILED: *mut c_void = !0usize as *mut c_void;
}

/// A zeroed memory region. `large` tells whether explicit OS huge pages back it (or THP on Linux).
pub struct Region {
    ptr: *mut u8,
    len: usize,
    pub large: bool,
    #[cfg(unix)]
    mapped_len: usize,
    #[cfg(not(any(windows, unix)))]
    layout: std::alloc::Layout,
}
unsafe impl Send for Region {}
unsafe impl Sync for Region {}

impl Region {
    pub fn new(len: usize, want_large: bool) -> Option<Region> {
        #[cfg(windows)]
        unsafe {
            if want_large && enable_lock_memory_privilege() {
                let min = sys::GetLargePageMinimum();
                if min > 0 {
                    let rounded = (len + min - 1) / min * min;
                    let p = sys::VirtualAlloc(std::ptr::null_mut(), rounded, sys::MEM_COMMIT | sys::MEM_RESERVE | sys::MEM_LARGE_PAGES, sys::PAGE_READWRITE);
                    if !p.is_null() {
                        return Some(Region { ptr: p as *mut u8, len: rounded, large: true });
                    }
                }
            }
            let p = sys::VirtualAlloc(std::ptr::null_mut(), len, sys::MEM_COMMIT | sys::MEM_RESERVE, sys::PAGE_READWRITE);
            if p.is_null() {
                return None;
            }
            Some(Region { ptr: p as *mut u8, len, large: false })
        }
        #[cfg(unix)]
        unsafe {
            const HUGE_2M: usize = 2 * 1024 * 1024;
            let rw = unix::PROT_READ | unix::PROT_WRITE;
            #[cfg(target_os = "linux")]
            if want_large {
                let rounded = (len + HUGE_2M - 1) & !(HUGE_2M - 1);
                let p = unix::mmap(std::ptr::null_mut(), rounded, rw, unix::MAP_PRIVATE | unix::MAP_ANON | unix::MAP_HUGETLB, -1, 0);
                if p != unix::MAP_FAILED && !p.is_null() {
                    return Some(Region { ptr: p as *mut u8, len, large: true, mapped_len: rounded });
                }
                // Unprivileged fallback: 2 MiB-aligned mmap + MADV_HUGEPAGE so Transparent Huge Pages back every PMD entry without root.
                let over = rounded + HUGE_2M;
                let raw = unix::mmap(std::ptr::null_mut(), over, rw, unix::MAP_PRIVATE | unix::MAP_ANON, -1, 0);
                if raw != unix::MAP_FAILED && !raw.is_null() {
                    let base = raw as usize;
                    let aligned = (base + HUGE_2M - 1) & !(HUGE_2M - 1);
                    let head = aligned - base;
                    let tail = over - head - rounded;
                    if head > 0 {
                        unix::munmap(base as *mut c_void, head);
                    }
                    if tail > 0 {
                        unix::munmap((aligned + rounded) as *mut c_void, tail);
                    }
                    let thp_ok = unix::madvise(aligned as *mut c_void, rounded, unix::MADV_HUGEPAGE) == 0;
                    return Some(Region { ptr: aligned as *mut u8, len, large: thp_ok, mapped_len: rounded });
                }
            }
            let _ = want_large;
            let mapped = (len + 4095) & !4095;
            let p = unix::mmap(std::ptr::null_mut(), mapped, rw, unix::MAP_PRIVATE | unix::MAP_ANON, -1, 0);
            if p == unix::MAP_FAILED || p.is_null() {
                return None;
            }
            Some(Region { ptr: p as *mut u8, len, large: false, mapped_len: mapped })
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = want_large;
            let layout = std::alloc::Layout::from_size_align(len, 4096).ok()?;
            let p = unsafe { std::alloc::alloc_zeroed(layout) };
            if p.is_null() {
                return None;
            }
            Some(Region { ptr: p, len, large: false, layout })
        }
    }
    pub fn ptr(&self) -> *mut u8 {
        self.ptr
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn as_u64(&self) -> *mut u64 {
        self.ptr as *mut u64
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            sys::VirtualFree(self.ptr as *mut c_void, 0, sys::MEM_RELEASE);
        }
        #[cfg(unix)]
        unsafe {
            unix::munmap(self.ptr as *mut c_void, self.mapped_len);
        }
        #[cfg(not(any(windows, unix)))]
        unsafe {
            std::alloc::dealloc(self.ptr, self.layout);
        }
    }
}

/// Try to enable SeLockMemoryPrivilege for the current process (needed for Windows large pages).
#[cfg(windows)]
pub unsafe fn enable_lock_memory_privilege() -> bool {
    let mut token: *mut c_void = std::ptr::null_mut();
    if sys::OpenProcessToken(sys::GetCurrentProcess(), 0x20 | 0x8, &mut token) == 0 {
        return false;
    }
    let mut luid: u64 = 0;
    let ok = sys::LookupPrivilegeValueA(std::ptr::null(), b"SeLockMemoryPrivilege\0".as_ptr(), &mut luid);
    let mut res = false;
    if ok != 0 {
        let mut tp = [0u8; 16];
        tp[0..4].copy_from_slice(&1u32.to_le_bytes());
        tp[4..12].copy_from_slice(&luid.to_le_bytes());
        tp[12..16].copy_from_slice(&2u32.to_le_bytes()); // SE_PRIVILEGE_ENABLED
        sys::AdjustTokenPrivileges(token, 0, tp.as_ptr(), 0, std::ptr::null_mut(), std::ptr::null_mut());
        res = sys::GetLastError() == 0;
    }
    sys::CloseHandle(token);
    res
}

/// Pin the calling thread to one logical processor.
pub fn pin_current_thread(cpu: usize) -> bool {
    #[cfg(windows)]
    unsafe {
        if cpu >= 64 {
            return false;
        }
        sys::SetThreadAffinityMask(sys::GetCurrentThread(), 1usize << cpu) != 0
    }
    #[cfg(target_os = "linux")]
    unsafe {
        if cpu >= 1024 {
            return false;
        }
        let mut mask = [0u64; 16];
        mask[cpu / 64] = 1u64 << (cpu % 64);
        unix::sched_setaffinity(0, std::mem::size_of_val(&mask), mask.as_ptr()) == 0
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = cpu;
        false
    }
}

pub fn set_thread_below_normal() {
    #[cfg(windows)]
    unsafe {
        sys::SetThreadPriority(sys::GetCurrentThread(), -1);
    }
    #[cfg(unix)]
    unsafe {
        let _ = unix::nice(10);
    }
}

pub fn set_process_below_normal() {
    #[cfg(windows)]
    unsafe {
        sys::SetPriorityClass(sys::GetCurrentProcess(), 0x4000);
    }
    #[cfg(unix)]
    unsafe {
        let _ = unix::nice(10);
    }
}

pub fn set_thread_affinity_mask(mask: usize) -> bool {
    #[cfg(windows)]
    unsafe {
        sys::SetThreadAffinityMask(sys::GetCurrentThread(), mask) != 0
    }
    #[cfg(target_os = "linux")]
    unsafe {
        let mut set = [0u64; 16];
        set[0] = mask as u64;
        unix::sched_setaffinity(0, std::mem::size_of_val(&set), set.as_ptr()) == 0
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = mask;
        false
    }
}

/// Logical CPU descriptor: index, efficiency class (higher = performance core), core id (SMT siblings share it).
#[derive(Clone, Debug)]
pub struct CpuInfo {
    pub cpu: usize,
    pub eff_class: u8,
    pub core: usize,
}

/// Enumerate logical CPUs with their physical core ID and hybrid efficiency class (Windows 10+ & Linux sysfs).
pub fn cpu_topology() -> Vec<CpuInfo> {
    #[cfg(windows)]
    unsafe {
        let mut len: u32 = 0;
        sys::GetLogicalProcessorInformationEx(0, std::ptr::null_mut(), &mut len);
        if len == 0 {
            return vec![];
        }
        let mut buf = vec![0u8; len as usize];
        if sys::GetLogicalProcessorInformationEx(0, buf.as_mut_ptr(), &mut len) == 0 {
            return vec![];
        }
        let mut out = vec![];
        let mut off = 0usize;
        let mut core = 0usize;
        while off + 8 <= len as usize {
            let rel = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
            let size = u32::from_le_bytes(buf[off + 4..off + 8].try_into().unwrap()) as usize;
            if rel == 0 {
                let eff = buf[off + 9];
                let gcount = u16::from_le_bytes(buf[off + 30..off + 32].try_into().unwrap()) as usize;
                for g in 0..gcount {
                    let o = off + 32 + g * 16;
                    let mask = u64::from_le_bytes(buf[o..o + 8].try_into().unwrap());
                    let group = u16::from_le_bytes(buf[o + 8..o + 10].try_into().unwrap());
                    if group != 0 {
                        continue;
                    }
                    for b in 0..64 {
                        if mask >> b & 1 == 1 {
                            out.push(CpuInfo { cpu: b, eff_class: eff, core });
                        }
                    }
                }
                core += 1;
            }
            if size == 0 {
                break;
            }
            off += size;
        }
        out.sort_by_key(|c| c.cpu);
        out
    }
    #[cfg(target_os = "linux")]
    {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir("/sys/devices/system/cpu") else { return out };
        for entry in rd.flatten() {
            let name = entry.file_name();
            let Some(s) = name.to_str() else { continue };
            let Some(num) = s.strip_prefix("cpu").and_then(|n| n.parse::<usize>().ok()) else { continue };
            let p = entry.path();
            let read_usize = |rel: &str| -> Option<usize> {
                std::fs::read_to_string(p.join(rel)).ok()?.trim().parse().ok()
            };
            let pkg = read_usize("topology/physical_package_id").unwrap_or(0);
            let cid = read_usize("topology/core_id").unwrap_or(num);
            let core = (pkg << 16) | cid;
            // Hybrid Intel/ARM on Linux exposes cpu_capacity (1024 = P-core, <1024 = E-core) or max_freq
            let cap = read_usize("cpu_capacity")
                .or_else(|| read_usize("cpufreq/cpuinfo_max_freq").map(|khz| khz / 100_000))
                .unwrap_or(1)
                .min(255) as u8;
            out.push(CpuInfo { cpu: num, eff_class: cap, core });
        }
        out.sort_by_key(|c| c.cpu);
        out
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        vec![]
    }
}
