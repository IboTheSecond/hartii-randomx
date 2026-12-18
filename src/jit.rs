//! x86-64 JIT: (1) SuperscalarHash dataset-item builder, (2) per-program RandomX VM loop.
use crate::asm::*;
#[cfg(windows)]
use crate::mem::sys;
#[cfg(unix)]
use crate::mem::unix;
use crate::superscalar::*;
use crate::vm::{Decoded, Kind};

/// Write-once W^X executable code buffer (allocated RW, copied once, then locked RX).
pub struct CodeBuf {
    ptr: *mut u8,
    cap: usize,
}
unsafe impl Send for CodeBuf {}
unsafe impl Sync for CodeBuf {}

impl CodeBuf {
    pub fn new(cap: usize) -> Option<CodeBuf> {
        #[cfg(windows)]
        unsafe {
            let p = sys::VirtualAlloc(std::ptr::null_mut(), cap, sys::MEM_COMMIT | sys::MEM_RESERVE, sys::PAGE_READWRITE);
            if p.is_null() {
                return None;
            }
            Some(CodeBuf { ptr: p as *mut u8, cap })
        }
        #[cfg(unix)]
        unsafe {
            let p = unix::mmap(
                std::ptr::null_mut(),
                cap,
                unix::PROT_READ | unix::PROT_WRITE,
                unix::MAP_PRIVATE | unix::MAP_ANON,
                -1,
                0,
            );
            if p == unix::MAP_FAILED || p.is_null() {
                return None;
            }
            Some(CodeBuf { ptr: p as *mut u8, cap })
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = cap;
            None
        }
    }
    pub fn load(&mut self, code: &[u8]) -> Option<*const u8> {
        assert!(code.len() <= self.cap, "jit buffer too small");
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), self.ptr, code.len());
            #[cfg(windows)]
            {
                let mut old = 0u32;
                if sys::VirtualProtect(self.ptr as *mut _, self.cap, sys::PAGE_EXECUTE_READ, &mut old) == 0 {
                    return None;
                }
                sys::FlushInstructionCache(sys::GetCurrentProcess(), self.ptr as *const _, code.len());
            }
            #[cfg(unix)]
            {
                if unix::mprotect(self.ptr as *mut _, self.cap, unix::PROT_READ | unix::PROT_EXEC) != 0 {
                    return None;
                }
            }
        }
        Some(self.ptr)
    }
}
impl Drop for CodeBuf {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            sys::VirtualFree(self.ptr as *mut _, 0, sys::MEM_RELEASE);
        }
        #[cfg(unix)]
        unsafe {
            unix::munmap(self.ptr as *mut _, self.cap);
        }
    }
}

#[inline(always)]
fn r(i: u8) -> u8 {
    8 + i
}

// ------------------------------------------------------------------------------------------
// SuperscalarHash item builder
// ------------------------------------------------------------------------------------------

/// `fn(cache: *const u8, out: *mut u8, first_item: u64, count: u64)` (Windows x64 ABI on all x86_64 OSes).
pub type ItemFn = unsafe extern "win64" fn(*const u8, *mut u8, u64, u64);

pub struct ItemJit {
    _code: CodeBuf,
    pub func: ItemFn,
}
unsafe impl Send for ItemJit {}
unsafe impl Sync for ItemJit {}

pub fn emit_ss_body(a: &mut Asm, p: &SsProgram) {
    for ins in &p.instrs {
        let d = r(ins.dst);
        let s = r(ins.src);
        let imm = ins.imm32 as i32;
        match ins.opcode {
            ISUB_R => a.sub_rr(d, s),
            IXOR_R => a.xor_rr(d, s),
            IADD_RS => a.lea64(d, memx(d, s, 1 << ((ins.mod_ >> 2) & 3), 0)),
            IMUL_R => a.imul_rr(d, s),
            IROR_C => a.ror_ri(d, (ins.imm32 & 63) as u8),
            IADD_C7 | IADD_C8 | IADD_C9 => a.add_ri(d, imm),
            IXOR_C7 | IXOR_C8 | IXOR_C9 => a.xor_ri(d, imm),
            IMULH_R => {
                a.mov_rr(RAX, d);
                a.mul_r(s);
                a.mov_rr(d, RDX);
            }
            ISMULH_R => {
                a.mov_rr(RAX, d);
                a.imul1_r(s);
                a.mov_rr(d, RDX);
            }
            IMUL_RCP => {
                a.mov_ri64(RAX, reciprocal(ins.imm32));
                a.imul_rr(d, RAX);
            }
            _ => panic!("bad superscalar op"),
        }
    }
}

pub fn build_item_jit(progs: &[SsProgram]) -> Option<ItemJit> {
    let mut a = Asm::new();
    for x in [RBX, RBP, RSI, RDI, 12, 13, 14, 15] {
        a.push(x);
    }
    a.mov_rr(RSI, RCX); // cache
    a.mov_rr(RDI, RDX); // out
    a.mov_rr(RBX, 8); // item (r8)
    a.mov_rr(RBP, 9); // count (r9)
    let top = a.pos();
    // Software-pipeline L1 cache line for item + 2 (k == 0 initial cache address) while computing current item
    a.lea32(RCX, mem(RBX, 2));
    a.and_ri32(RCX, (CACHE_ITEMS - 1) as i32);
    a.shl_ri32(RCX, 6);
    a.prefetcht0(memx(RSI, RCX, 1, 0));
    // initial register state
    a.mov_rr(r(0), RBX);
    a.add_ri(r(0), 1);
    a.mov_ri64(RAX, 6364136223846793005);
    a.imul_rr(r(0), RAX);
    for i in 1..8u8 {
        a.mov_ri64(r(i), SS_ADDS[i as usize - 1]);
        a.xor_rr(r(i), r(0));
    }
    for (k, p) in progs.iter().enumerate() {
        if k == 0 {
            a.mov_rr32(RCX, RBX);
        } else {
            a.mov_rr32(RCX, r(progs[k - 1].address_reg as u8));
        }
        a.and_ri32(RCX, (CACHE_ITEMS - 1) as i32);
        a.shl_ri32(RCX, 6);
        a.add_rr(RCX, RSI);
        a.prefetcht0(mem(RCX, 0));
        emit_ss_body(&mut a, p);
        for i in 0..8u8 {
            a.xor_rm(r(i), mem(RCX, 8 * i as i32));
        }
    }
    for i in 0..8u8 {
        a.store64(mem(RDI, 8 * i as i32), r(i));
    }
    a.add_ri(RDI, 64);
    a.add_ri(RBX, 1);
    a.sub_ri(RBP, 1);
    a.jcc_to(Asm::JNZ, top);
    for x in [15, 14, 13, 12, RDI, RSI, RBP, RBX] {
        a.pop(x);
    }
    a.ret();
    let mut code = CodeBuf::new(a.buf.len().max(4096) + 4096)?;
    let p = code.load(&a.buf)?;
    let func: ItemFn = unsafe { std::mem::transmute(p) };
    Some(ItemJit { _code: code, func })
}

// ------------------------------------------------------------------------------------------
// RandomX VM program JIT
// ------------------------------------------------------------------------------------------

/// State shared between Rust and a JIT-compiled program run. Offsets are baked into the emitted code.
#[repr(C, align(64))]
pub struct JitCtx {
    pub r: [u64; 8],        // 0
    pub f: [[f64; 2]; 4],   // 64
    pub e: [[f64; 2]; 4],   // 128
    pub a: [[f64; 2]; 4],   // 192
    pub ma: u64,            // 256
    pub mx: u64,            // 264
    pub dataset: u64,       // 272  dataset base + program dataset offset
    pub scratch: u64,       // 280
    pub iter: u32,          // 288
    pub fprc: u32,          // 292
    pub mxcsr: u32,         // 296
    pub _pad: u32,
    pub mask_and: [u64; 2], // 304
    pub mask_or: [u64; 2],  // 320
    pub scal: [u64; 2],     // 336
    pub sp0: u64,           // 352
    pub sp1: u64,           // 360
}

/// Two contexts back to back for the interleaved (two hashes per thread) JIT.
#[repr(C)]
pub struct PairCtx {
    pub a: JitCtx,
    pub b: JitCtx,
}
pub const CTX_SIZE: i32 = std::mem::size_of::<JitCtx>() as i32;
const O_R: i32 = 0;
const O_F: i32 = 64;
const O_E: i32 = 128;
const O_A: i32 = 192;
const O_MA: i32 = 256;
const O_MX: i32 = 264;
const O_DS: i32 = 272;
const O_SP: i32 = 280;
const O_ITER: i32 = 288;
const O_FPRC: i32 = 292;
const O_AND: i32 = 304;
const O_OR: i32 = 320;
const O_SCAL: i32 = 336;
const O_MXCSR: i32 = 296;
const O_SP0: i32 = 352;
const O_SP1: i32 = 360;

pub const L1_MASK: u32 = 16376;
pub const L2_MASK: u32 = 262136;
pub const L3_MASK: u32 = 2097144;

/// Code-generation variants that were chosen by micro-benchmark (`hartii-rx tune`).
#[derive(Clone, Copy, Debug)]
pub struct Opts {
    /// ISWAP_R as three movs through rax (true) or xchg (false)
    pub swap_movs: bool,
    /// CFROUND: skip ldmxcsr when the rounding mode does not change
    pub mxcsr_skip: bool,
    /// dataset prefetch hint: 0 none, 1 T0, 2 NTA, 3 T1
    pub prefetch: u8,
}
impl Default for Opts {
    fn default() -> Opts {
        Opts { swap_movs: true, mxcsr_skip: true, prefetch: 1 }
    }
}

pub type ProgFn = unsafe extern "win64" fn(*mut JitCtx);

pub const REGION_OFF: usize = 1024;
pub const EPI_OFF: usize = 512;
pub const EPI2_OFF: usize = 768;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Single,
    PairA,
    PairB,
}

/// Emitted ONCE per thread: prologue (saves callee-saved state, loads the context, sets MXCSR), ends with a
/// jump into the patched program region.
pub fn emit_prologue(a: &mut Asm) {
    a.clear();
    for x in [RBX, RBP, RSI, RDI, 12, 13, 14, 15] {
        a.push(x);
    }
    a.sub_ri64_rsp(0xB8);
    for k in 0..10u8 {
        a.movaps_store(mem(RSP, 16 * k as i32), 6 + k);
    }
    a.mov_rr(RBP, RCX);
    for i in 0..8u8 {
        a.load64(r(i), mem(RBP, O_R + 8 * i as i32));
    }
    for k in 0..4u8 {
        a.movaps_load(8 + k, mem(RBP, O_A + 16 * k as i32));
    }
    a.movaps_load(13, mem(RBP, O_AND));
    a.movaps_load(14, mem(RBP, O_OR));
    a.movaps_load(15, mem(RBP, O_SCAL));
    a.load64(RBX, mem(RBP, O_SP));
    a.stmxcsr(mem(RSP, 168));
    a.load32(RAX, mem(RBP, O_FPRC));
    a.shl_ri32(RAX, 13);
    a.or_ri32(RAX, 0x9FC0);
    a.store32(mem(RSP, 160), RAX);
    a.store32(mem(RSP, 176), RAX);
    a.ldmxcsr(mem(RSP, 160));
    a.load32(RSI, mem(RBP, O_MX));
    a.load32(RDI, mem(RBP, O_MA));
    a.jmp_abs(REGION_OFF as i64, 0);
    assert!(a.pos() < EPI_OFF);
}

/// Emitted ONCE per thread: epilogue (stores the register file, restores MXCSR and callee-saved state).
pub fn emit_epilogue(a: &mut Asm) {
    a.clear();
    for i in 0..8u8 {
        a.store64(mem(RBP, O_R + 8 * i as i32), r(i));
    }
    for k in 0..4u8 {
        a.movaps_store(mem(RBP, O_F + 16 * k as i32), k);
        a.movaps_store(mem(RBP, O_E + 16 * k as i32), 4 + k);
    }
    a.stmxcsr(mem(RSP, 160));
    a.load32(RAX, mem(RSP, 160));
    a.shr_ri64(RAX, 13);
    a.and_ri32(RAX, 3);
    a.store32(mem(RBP, O_FPRC), RAX);
    a.ldmxcsr(mem(RSP, 168));
    for k in 0..10u8 {
        a.movaps_load(6 + k, mem(RSP, 16 * k as i32));
    }
    a.add_ri64_rsp(0xB8);
    for x in [15, 14, 13, 12, RDI, RSI, RBP, RBX] {
        a.pop(x);
    }
    a.ret();
    assert!(a.pos() < EPI2_OFF - EPI_OFF);
}

/// Epilogue for the interleaved JIT: state is already stored by the loop tails.
pub fn emit_epilogue2(a: &mut Asm) {
    a.clear();
    a.ldmxcsr(mem(RSP, 168));
    for k in 0..10u8 {
        a.movaps_load(6 + k, mem(RSP, 16 * k as i32));
    }
    a.add_ri64_rsp(0xB8);
    for x in [15, 14, 13, 12, RDI, RSI, RBP, RBX] {
        a.pop(x);
    }
    a.ret();
}

/// Patched per program: loop head, the 256-instruction body, loop tail. Positions are relative to REGION_OFF.
pub fn emit_region(a: &mut Asm, dec: &Decoded, opts: &Opts, mode: Mode) -> Option<usize> {
    emit_region_ds(a, dec, opts, mode, 0)
}

pub fn emit_region_ds(a: &mut Asm, dec: &Decoded, opts: &Opts, mode: Mode, ds_imm: u64) -> Option<usize> {
    if mode != Mode::PairB {
        a.clear();
    }
    let pair = mode != Mode::Single;
    let co: i32 = if mode == Mode::PairB { CTX_SIZE } else { 0 };
    let mxslot = if pair { mem(RBP, co + O_MXCSR) } else { mem(RSP, 176) };
    if pair {
        a.ldmxcsr(mxslot);
        for i in 0..8u8 {
            a.load64(r(i), mem(RBP, co + O_R + 8 * i as i32));
        }
        for k in 0..4u8 {
            a.movaps_load(8 + k, mem(RBP, co + O_A + 16 * k as i32));
        }
        a.movaps_load(14, mem(RBP, co + O_OR));
        a.load64(RBX, mem(RBP, co + O_SP));
        a.load32(RSI, mem(RBP, co + O_SP0));
        a.load32(RDI, mem(RBP, co + O_SP1));
    }
    let loop_start = a.pos();
    let (rr0, rr1, rr2, rr3) = (dec.rr[0], dec.rr[1], dec.rr[2], dec.rr[3]);
    a.mov_rr(RAX, r(rr0));
    a.xor_rr(RAX, r(rr1));
    a.mov_rr(RDX, RAX);
    a.shr_ri64(RDX, 32);
    a.xor_rr32(RSI, RAX);
    a.and_ri32(RSI, 0x1fffc0);
    a.xor_rr32(RDI, RDX);
    a.and_ri32(RDI, 0x1fffc0);
    for i in 0..8u8 {
        a.xor_rm(r(i), memx(RBX, RSI, 1, 8 * i as i32));
    }
    for k in 0..4u8 {
        a.cvtdq2pd_m(k, memx(RBX, RDI, 1, 8 * k as i32));
        a.cvtdq2pd_m(4 + k, memx(RBX, RDI, 1, 32 + 8 * k as i32));
        a.andps(4 + k, 13);
        a.orps(4 + k, 14);
    }

    let mut starts = [0usize; 257];
    for (i, op) in dec.ops.iter().enumerate() {
        starts[i] = a.pos();
        let d = r(op.dst);
        let s = r(op.src);
        let fd = op.dst; // f/e index (0..3) for F ops, 0..7 for FSWAP
        // helper: compute masked scratchpad address of [src + imm] into eax (or constant)
        macro_rules! addr_eax {
            () => {
                a.lea32(RAX, mem(s, op.imm as i32));
                a.and_ri32(RAX, op.mask as i32);
            };
        }
        match op.kind {
            Kind::IaddRs => {
                let sc = 1u8 << op.aux;
                if op.imm_used {
                    a.lea64(d, memx(d, s, sc, op.imm as i32));
                } else {
                    a.lea64(d, memx(d, s, sc, 0));
                }
            }
            Kind::IaddM | Kind::IsubM | Kind::ImulM | Kind::IxorM => {
                let m = if op.zero_base {
                    mem(RBX, (op.imm as i32 as u32 & op.mask) as i32)
                } else {
                    addr_eax!();
                    memx(RBX, RAX, 1, 0)
                };
                match op.kind {
                    Kind::IaddM => a.add_rm(d, m),
                    Kind::IsubM => a.sub_rm(d, m),
                    Kind::ImulM => a.imul_rm(d, m),
                    _ => a.xor_rm(d, m),
                }
            }
            Kind::IsubR => {
                if op.use_imm { a.sub_ri(d, op.imm as i32) } else { a.sub_rr(d, s) }
            }
            Kind::ImulR => {
                if op.use_imm { a.imul_rri(d, d, op.imm as i32) } else { a.imul_rr(d, s) }
            }
            Kind::IxorR => {
                if op.use_imm { a.xor_ri(d, op.imm as i32) } else { a.xor_rr(d, s) }
            }
            Kind::ImulRcp => {
                a.mov_ri64(RAX, op.imm);
                a.imul_rr(d, RAX);
            }
            Kind::ImulhR => {
                a.mov_rr(RAX, d);
                a.mul_r(s);
                a.mov_rr(d, RDX);
            }
            Kind::IsmulhR => {
                a.mov_rr(RAX, d);
                a.imul1_r(s);
                a.mov_rr(d, RDX);
            }
            Kind::ImulhM | Kind::IsmulhM => {
                let m = if op.zero_base {
                    mem(RBX, (op.imm as i32 as u32 & op.mask) as i32)
                } else {
                    a.lea32(RCX, mem(s, op.imm as i32));
                    a.and_ri32(RCX, op.mask as i32);
                    memx(RBX, RCX, 1, 0)
                };
                a.mov_rr(RAX, d);
                if op.kind == Kind::ImulhM { a.mul_m(m) } else { a.imul1_m(m) }
                a.mov_rr(d, RDX);
            }
            Kind::InegR => a.neg(d),
            Kind::IrorR | Kind::IrolR => {
                if op.use_imm {
                    let n = (op.imm & 63) as u8;
                    if op.kind == Kind::IrorR { a.ror_ri(d, n) } else { a.rol_ri(d, n) }
                } else {
                    a.mov_rr32(RCX, s);
                    if op.kind == Kind::IrorR { a.ror_cl(d) } else { a.rol_cl(d) }
                }
            }
            Kind::IswapR => {
                if opts.swap_movs {
                    a.mov_rr(RAX, d);
                    a.mov_rr(d, s);
                    a.mov_rr(s, RAX);
                } else {
                    a.xchg_rr(d, s)
                }
            }
            Kind::FswapR => a.shufpd_swap(fd),
            Kind::FaddR => a.addpd(fd, 8 + op.src),
            Kind::FsubR => a.subpd(fd, 8 + op.src),
            Kind::FaddM | Kind::FsubM => {
                addr_eax!();
                a.cvtdq2pd_m(12, memx(RBX, RAX, 1, 0));
                if op.kind == Kind::FaddM { a.addpd(fd, 12) } else { a.subpd(fd, 12) }
            }
            Kind::FscalR => a.xorpd(fd, 15),
            Kind::FmulR => a.mulpd(4 + fd, 8 + op.src),
            Kind::FdivM => {
                addr_eax!();
                a.cvtdq2pd_m(12, memx(RBX, RAX, 1, 0));
                a.andps(12, 13);
                a.orps(12, 14);
                a.divpd(4 + fd, 12);
            }
            Kind::FsqrtR => a.sqrtpd(4 + fd, 4 + fd),
            Kind::Cbranch => {
                a.add_ri(d, op.imm as i32);
                a.test_ri64(d, op.mask as i32);
                let target = starts[(op.aux + 1) as usize];
                a.jcc_to(Asm::JZ, target);
            }
            Kind::Cfround => {
                a.mov_rr(RAX, s);
                let n = (op.imm & 63) as u8;
                if n != 0 {
                    a.ror_ri(RAX, n);
                }
                a.and_ri32(RAX, 3);
                a.shl_ri32(RAX, 13);
                a.or_ri32(RAX, 0x9FC0);
                if opts.mxcsr_skip {
                    a.cmp_rm32(RAX, mxslot);
                    let skip = a.jcc_fwd(Asm::JE);
                    a.store32(mxslot, RAX);
                    if !pair {
                        a.store32(mem(RSP, 160), RAX);
                    }
                    a.ldmxcsr(if pair { mxslot } else { mem(RSP, 160) });
                    a.patch_here(skip);
                } else {
                    if pair {
                        a.store32(mxslot, RAX);
                        a.ldmxcsr(mxslot);
                    } else {
                        a.store32(mem(RSP, 160), RAX);
                        a.ldmxcsr(mem(RSP, 160));
                    }
                }
            }
            Kind::Istore => {
                a.lea32(RAX, mem(d, op.imm as i32));
                a.and_ri32(RAX, op.mask as i32);
                a.store64(memx(RBX, RAX, 1, 0), s);
            }
            Kind::Nop => {}
        }
        // Speculative early DRAM prefetch: once the final Cbranch and final write to rr2/rr3 finish (~14% of programs,
        // mean ~12 instructions before the loop tail), issue the next dataset cache-line prefetch early.
        if opts.prefetch != 0 && dec.early_prefetch_after == Some(i) {
            a.load32(RAX, mem(RBP, co + O_MX));
            a.xor_rr32(RAX, r(rr2));
            a.xor_rr32(RAX, r(rr3));
            a.and_ri32(RAX, 0x7fffffc0);
            if ds_imm != 0 {
                a.mov_ri64(RDX, ds_imm);
            } else {
                a.load64(RDX, mem(RBP, co + O_DS));
            }
            match opts.prefetch {
                1 => a.prefetch_hint(memx(RDX, RAX, 1, 0), 1),
                2 => a.prefetch_hint(memx(RDX, RAX, 1, 0), 0),
                3 => a.prefetch_hint(memx(RDX, RAX, 1, 0), 2),
                _ => {}
            }
        }
    }
    let _ = starts[255];

    // end of iteration
    a.load32(RAX, mem(RBP, co + O_MX));
    a.xor_rr32(RAX, r(rr2));
    a.xor_rr32(RAX, r(rr3));
    a.and_ri32(RAX, 0x7fffffc0);
    a.load32(RCX, mem(RBP, co + O_MA));
    if ds_imm != 0 {
        a.mov_ri64(RDX, ds_imm);
    } else {
        a.load64(RDX, mem(RBP, co + O_DS));
    }
    if dec.early_prefetch_after.is_none() {
        match opts.prefetch {
            1 => a.prefetch_hint(memx(RDX, RAX, 1, 0), 1),
            2 => a.prefetch_hint(memx(RDX, RAX, 1, 0), 0),
            3 => a.prefetch_hint(memx(RDX, RAX, 1, 0), 2),
            _ => {}
        }
    }
    for i in 0..8u8 {
        a.xor_rm(r(i), memx(RDX, RCX, 1, 8 * i as i32));
    }
    a.store32(mem(RBP, co + O_MA), RAX);
    a.store32(mem(RBP, co + O_MX), RCX);
    for i in 0..8u8 {
        a.store64(memx(RBX, RDI, 1, 8 * i as i32), r(i));
    }
    for k in 0..4u8 {
        a.xorpd(k, 4 + k);
        a.movups_store(memx(RBX, RSI, 1, 16 * k as i32), k);
    }
    a.xor_rr32(RSI, RSI);
    a.xor_rr32(RDI, RDI);
    if pair {
        for i in 0..8u8 {
            a.store64(mem(RBP, co + O_R + 8 * i as i32), r(i));
        }
        for k in 0..4u8 {
            a.movaps_store(mem(RBP, co + O_F + 16 * k as i32), k);
            a.movaps_store(mem(RBP, co + O_E + 16 * k as i32), 4 + k);
        }
        a.store32(mem(RBP, co + O_SP0), RSI);
        a.store32(mem(RBP, co + O_SP1), RDI);
        if mode == Mode::PairA {
            return Some(a.jmp_fwd());
        }
        a.dec_m32(mem(RBP, O_ITER));
        a.jcc_to(Asm::JNZ, 0);
        a.jmp_abs(EPI2_OFF as i64, REGION_OFF as i64);
        return None;
    }
    a.dec_m32(mem(RBP, O_ITER));
    a.jcc_to(Asm::JNZ, loop_start);

    a.jmp_abs(EPI_OFF as i64, REGION_OFF as i64);
    None
}

pub fn init_ctx_consts(ctx: &mut JitCtx, dec: &Decoded) {
    ctx.mask_and = [0x00ff_ffff_ffff_ffff; 2];
    ctx.mask_or = [dec.e_mask[0], dec.e_mask[1]];
    ctx.scal = [0x80F0_0000_0000_0000; 2];
}

/// Per-thread VM program JIT. The prologue and epilogue are emitted once; for every RandomX program only the
/// region at REGION_OFF (loop head, 256-instruction body, loop tail) is rewritten in place. With `wx` the page
/// range is flipped RW while patching and RX while executing; otherwise the buffer stays RWX.
pub struct ProgJit {
    ptr: *mut u8,
    cap: usize,
    wx: bool,
    asm: Asm,
    pub opts: Opts,
}
unsafe impl Send for ProgJit {}

impl ProgJit {
    pub fn new(wx: bool, opts: Opts) -> Option<ProgJit> {
        #[cfg(windows)]
        unsafe {
            let cap = 65536;
            let prot = if wx { sys::PAGE_READWRITE } else { sys::PAGE_EXECUTE_READWRITE };
            let p = sys::VirtualAlloc(std::ptr::null_mut(), cap, sys::MEM_COMMIT | sys::MEM_RESERVE, prot);
            if p.is_null() {
                return None;
            }
            let mut pj = ProgJit { ptr: p as *mut u8, cap, wx, asm: Asm::new(), opts };
            let mut a = Asm::new();
            emit_prologue(&mut a);
            std::ptr::copy_nonoverlapping(a.buf.as_ptr(), pj.ptr, a.buf.len());
            emit_epilogue(&mut a);
            std::ptr::copy_nonoverlapping(a.buf.as_ptr(), pj.ptr.add(EPI_OFF), a.buf.len());
            emit_epilogue2(&mut a);
            std::ptr::copy_nonoverlapping(a.buf.as_ptr(), pj.ptr.add(EPI2_OFF), a.buf.len());
            if wx {
                let mut old = 0u32;
                if sys::VirtualProtect(pj.ptr as *mut _, pj.cap, sys::PAGE_EXECUTE_READ, &mut old) == 0 {
                    return None;
                }
            }
            let _ = &mut pj;
            Some(pj)
        }
        #[cfg(unix)]
        unsafe {
            let cap = 65536;
            let prot = if wx { unix::PROT_READ | unix::PROT_WRITE } else { unix::PROT_READ | unix::PROT_WRITE | unix::PROT_EXEC };
            let p = unix::mmap(std::ptr::null_mut(), cap, prot, unix::MAP_PRIVATE | unix::MAP_ANON, -1, 0);
            if p == unix::MAP_FAILED || p.is_null() {
                return None;
            }
            let mut pj = ProgJit { ptr: p as *mut u8, cap, wx, asm: Asm::new(), opts };
            let mut a = Asm::new();
            emit_prologue(&mut a);
            std::ptr::copy_nonoverlapping(a.buf.as_ptr(), pj.ptr, a.buf.len());
            emit_epilogue(&mut a);
            std::ptr::copy_nonoverlapping(a.buf.as_ptr(), pj.ptr.add(EPI_OFF), a.buf.len());
            emit_epilogue2(&mut a);
            std::ptr::copy_nonoverlapping(a.buf.as_ptr(), pj.ptr.add(EPI2_OFF), a.buf.len());
            if wx {
                if unix::mprotect(pj.ptr as *mut _, pj.cap, unix::PROT_READ | unix::PROT_EXEC) != 0 {
                    return None;
                }
            }
            let _ = &mut pj;
            Some(pj)
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (wx, opts);
            None
        }
    }

    /// Patch the program region for `dec` and return the entry point.
    pub fn patch(&mut self, dec: &Decoded) -> ProgFn {
        self.patch_ds(dec, 0)
    }

    /// Patch the program region with a self-modifying 64-bit baked `dataset + offset` immediate pointer.
    pub fn patch_ds(&mut self, dec: &Decoded, ds_imm: u64) -> ProgFn {
        emit_region_ds(&mut self.asm, dec, &self.opts, Mode::Single, ds_imm);
        self.install()
    }

    /// Patch the region with two interleaved programs (one iteration of A, then one of B, ...).
    pub fn patch_pair(&mut self, da: &Decoded, db: &Decoded) -> ProgFn {
        self.patch_pair_ds(da, db, 0, 0)
    }

    /// Patch interleaved pair with baked 64-bit dataset immediate pointers for both lanes.
    pub fn patch_pair_ds(&mut self, da: &Decoded, db: &Decoded, ds_a: u64, ds_b: u64) -> ProgFn {
        let fix = emit_region_ds(&mut self.asm, da, &self.opts, Mode::PairA, ds_a).unwrap();
        self.asm.patch_here(fix);
        emit_region_ds(&mut self.asm, db, &self.opts, Mode::PairB, ds_b);
        self.install()
    }

    fn install(&mut self) -> ProgFn {
        let len = self.asm.buf.len();
        assert!(REGION_OFF + len <= self.cap);
        #[cfg(windows)]
        unsafe {
            let span = (REGION_OFF + len + 4095) & !4095;
            let mut old = 0u32;
            if self.wx {
                assert!(sys::VirtualProtect(self.ptr as *mut _, span, sys::PAGE_READWRITE, &mut old) != 0, "VirtualProtect RW failed");
            }
            std::ptr::copy_nonoverlapping(self.asm.buf.as_ptr(), self.ptr.add(REGION_OFF), len);
            if self.wx {
                assert!(sys::VirtualProtect(self.ptr as *mut _, span, sys::PAGE_EXECUTE_READ, &mut old) != 0, "VirtualProtect RX failed");
            }
            sys::FlushInstructionCache(sys::GetCurrentProcess(), self.ptr as *const _, REGION_OFF + len);
        }
        #[cfg(unix)]
        unsafe {
            let span = (REGION_OFF + len + 4095) & !4095;
            if self.wx {
                assert_eq!(unix::mprotect(self.ptr as *mut _, span, unix::PROT_READ | unix::PROT_WRITE), 0, "mprotect RW failed");
            }
            std::ptr::copy_nonoverlapping(self.asm.buf.as_ptr(), self.ptr.add(REGION_OFF), len);
            if self.wx {
                assert_eq!(unix::mprotect(self.ptr as *mut _, span, unix::PROT_READ | unix::PROT_EXEC), 0, "mprotect RX failed");
            }
        }
        unsafe { std::mem::transmute(self.ptr) }
    }
}
impl Drop for ProgJit {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            sys::VirtualFree(self.ptr as *mut _, 0, sys::MEM_RELEASE);
        }
        #[cfg(unix)]
        unsafe {
            unix::munmap(self.ptr as *mut _, self.cap);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_jit_codebuf_is_rx_not_rwx() {
        let progs = build_programs(b"test key 000");
        let ij = build_item_jit(&progs).expect("build_item_jit");
        let addr = ij.func as usize;
        #[cfg(windows)]
        unsafe {
            #[repr(C)]
            struct MemoryBasicInformation {
                base_address: *mut std::ffi::c_void,
                allocation_base: *mut std::ffi::c_void,
                allocation_protect: u32,
                partition_id: u16,
                region_size: usize,
                state: u32,
                protect: u32,
                type_: u32,
            }
            extern "system" {
                fn VirtualQuery(addr: *const std::ffi::c_void, buf: *mut MemoryBasicInformation, len: usize) -> usize;
            }
            let mut mbi: MemoryBasicInformation = std::mem::zeroed();
            let got = VirtualQuery(addr as *const _, &mut mbi, std::mem::size_of::<MemoryBasicInformation>());
            assert!(got > 0, "VirtualQuery failed");
            assert_eq!(mbi.protect, sys::PAGE_EXECUTE_READ, "ItemJit must be RX (W^X), got protect=0x{:x}", mbi.protect);
        }
        #[cfg(target_os = "linux")]
        {
            let maps = std::fs::read_to_string("/proc/self/maps").expect("read /proc/self/maps");
            let mut found = None;
            for line in maps.lines() {
                let mut parts = line.split_whitespace();
                let Some(range) = parts.next() else { continue };
                let Some(perms) = parts.next() else { continue };
                let Some((lo, hi)) = range.split_once('-') else { continue };
                let (Ok(lo), Ok(hi)) = (usize::from_str_radix(lo, 16), usize::from_str_radix(hi, 16)) else { continue };
                if addr >= lo && addr < hi {
                    found = Some(perms.to_string());
                    break;
                }
            }
            assert_eq!(found.as_deref(), Some("r-xp"), "ItemJit must be r-xp (W^X)");
        }
    }
}
