//! RandomX virtual machine: program decoding, reference interpreter, JIT driver and the full hash.
use crate::aes::*;
use crate::blake2b::*;
use crate::dataset::Cache;
use crate::jit::*;
use crate::mem::Region;
use crate::superscalar::reciprocal;
use std::arch::asm;
use std::arch::x86_64::*;
use std::sync::Arc;

pub const PROGRAM_SIZE: usize = 256;
pub const PROGRAM_BYTES: usize = 128 + PROGRAM_SIZE * 8;
pub const SCRATCH_BYTES: usize = 2 * 1024 * 1024;
pub const ITERATIONS: u32 = 2048;
pub const PROGRAM_COUNT: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    IaddRs, IaddM, IsubR, IsubM, ImulR, ImulM, ImulhR, ImulhM, IsmulhR, IsmulhM, ImulRcp, InegR, IxorR, IxorM,
    IrorR, IrolR, IswapR, FswapR, FaddR, FaddM, FsubR, FsubM, FscalR, FmulR, FdivM, FsqrtR, Cbranch, Cfround,
    Istore, Nop,
}
use Kind::*;
const TYPES: [Kind; 30] = [
    IaddRs, IaddM, IsubR, IsubM, ImulR, ImulM, ImulhR, ImulhM, IsmulhR, IsmulhM, ImulRcp, InegR, IxorR, IxorM,
    IrorR, IrolR, IswapR, FswapR, FaddR, FaddM, FsubR, FsubM, FscalR, FmulR, FdivM, FsqrtR, Cbranch, Cfround,
    Istore, Nop,
];
const FREQ: [usize; 30] = [16, 7, 16, 7, 16, 4, 4, 1, 4, 1, 8, 2, 15, 5, 8, 2, 4, 4, 16, 5, 16, 5, 6, 32, 4, 6, 25, 1, 16, 0];

fn lut() -> &'static [u8; 256] {
    static L: std::sync::OnceLock<[u8; 256]> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        let mut l = [0u8; 256];
        let mut p = 0;
        for t in 0..30 {
            for _ in 0..FREQ[t] {
                l[p] = t as u8;
                p += 1;
            }
        }
        assert_eq!(p, 256);
        l
    })
}

#[derive(Clone, Copy)]
pub struct Op {
    pub kind: Kind,
    pub dst: u8,
    pub src: u8,
    pub imm: u64,
    pub mask: u32,
    pub aux: i32,
    pub imm_used: bool,
    pub zero_base: bool,
    pub use_imm: bool,
}

pub struct Decoded {
    pub ops: [Op; PROGRAM_SIZE],
    pub rr: [u8; 4],
    pub e_mask: [u64; 2],
    pub a: [[u64; 2]; 4],
    pub ma: u32,
    pub mx: u32,
    pub dataset_offset: u64,
    /// Instruction index after which `rr[2]` and `rr[3]` are never modified and no `Cbranch` executes, allowing speculative early DRAM prefetch.
    pub early_prefetch_after: Option<usize>,
}

fn rd32(p: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(p[o..o + 4].try_into().unwrap())
}

pub fn decode(p: &[u8]) -> Decoded {
    let lut = lut();
    let mut a = [[0u64; 2]; 4];
    for e in 0..8 {
        let lo = rd32(p, 8 * e) as u64;
        let hi = rd32(p, 8 * e + 4);
        let hi2 = (((hi >> 27) + 1023) << 20) | (hi & 0xfffff);
        a[e / 2][e % 2] = lo | ((hi2 as u64) << 32);
    }
    let ar = rd32(p, 96);
    let rr = [(ar & 1) as u8, (2 + ((ar >> 1) & 1)) as u8, (4 + ((ar >> 2) & 1)) as u8, (6 + ((ar >> 3) & 1)) as u8];
    let emask = |lo: u32, hi: u32| -> u64 { ((lo & 0x3fffff) as u64) | (((((0x300 | ((hi >> 28) << 4)) as u32) << 20) as u64) << 32) };
    let e_mask = [emask(rd32(p, 112), rd32(p, 116)), emask(rd32(p, 120), rd32(p, 124))];
    let nop = Op { kind: Nop, dst: 0, src: 0, imm: 0, mask: 0, aux: 0, imm_used: false, zero_base: false, use_imm: false };
    let mut ops = [nop; PROGRAM_SIZE];
    let mut usage = [-1i32; 8];
    for i in 0..PROGRAM_SIZE {
        let b = &p[128 + 8 * i..128 + 8 * i + 8];
        let ty = TYPES[lut[b[0] as usize] as usize];
        let dst = b[1] & 7;
        let src8 = b[2] & 7;
        let dst4 = b[1] & 3;
        let src4 = b[2] & 3;
        let md = b[3];
        let imm32 = rd32(b, 4);
        let il = imm32 as i32 as i64 as u64;
        let mem_mask = if md & 3 != 0 { L1_MASK } else { L2_MASK };
        let mut o = nop;
        o.kind = ty;
        match ty {
            IaddRs => {
                o.dst = dst; o.src = src8; o.aux = ((md >> 2) & 3) as i32;
                if dst == 5 { o.imm_used = true; o.imm = il; }
                usage[dst as usize] = i as i32;
            }
            IaddM | IsubM | ImulM | ImulhM | IsmulhM | IxorM => {
                o.dst = dst; o.imm = il;
                if src8 != dst { o.src = src8; o.mask = mem_mask; } else { o.zero_base = true; o.mask = L3_MASK; }
                usage[dst as usize] = i as i32;
            }
            IsubR | ImulR | IxorR => {
                o.dst = dst;
                if src8 != dst { o.src = src8; } else { o.use_imm = true; o.imm = il; }
                usage[dst as usize] = i as i32;
            }
            ImulhR | IsmulhR => { o.dst = dst; o.src = src8; usage[dst as usize] = i as i32; }
            ImulRcp => {
                if imm32 != 0 && (imm32 & (imm32 - 1)) != 0 {
                    o.dst = dst; o.imm = reciprocal(imm32);
                    usage[dst as usize] = i as i32;
                } else { o.kind = Nop; }
            }
            InegR => { o.dst = dst; usage[dst as usize] = i as i32; }
            IrorR | IrolR => {
                o.dst = dst;
                if src8 != dst { o.src = src8; } else { o.use_imm = true; o.imm = imm32 as u64; }
                usage[dst as usize] = i as i32;
            }
            IswapR => {
                if src8 != dst { o.dst = dst; o.src = src8; usage[dst as usize] = i as i32; usage[src8 as usize] = i as i32; } else { o.kind = Nop; }
            }
            FswapR => { o.dst = dst; }
            FaddR | FsubR => { o.dst = dst4; o.src = src4; }
            FaddM | FsubM => { o.dst = dst4; o.src = src8; o.mask = mem_mask; o.imm = il; }
            FscalR => { o.dst = dst4; }
            FmulR => { o.dst = dst4; o.src = src4; }
            FdivM => { o.dst = dst4; o.src = src8; o.mask = mem_mask; o.imm = il; }
            FsqrtR => { o.dst = dst4; }
            Cbranch => {
                o.dst = dst; o.aux = usage[dst as usize];
                let shift = (md >> 4) as u32 + 8;
                let m = ((il as u32) | (1u32 << shift)) & !(1u32 << (shift - 1));
                o.imm = m as i32 as i64 as u64;
                o.mask = 255u32 << shift;
                for u in usage.iter_mut() { *u = i as i32; }
            }
            Cfround => { o.src = src8; o.imm = (imm32 & 63) as u64; }
            Istore => {
                o.dst = dst; o.src = src8; o.imm = il;
                o.mask = if (md >> 4) < 14 { mem_mask } else { L3_MASK };
            }
            Nop => {}
        }
        ops[i] = o;
    }

    // Compiler Pass 1: Dead Cfround Elimination.
    // If a Cfround is followed by another unconditional Cfround before any rounding-sensitive FP instruction
    // and with no Cbranch or branch landing target in between, its serializing ldmxcsr is 100% dead.
    let mut branch_targets = [false; PROGRAM_SIZE + 1];
    for op in &ops {
        if op.kind == Cbranch {
            let t = (op.aux + 1) as usize;
            if t <= PROGRAM_SIZE {
                branch_targets[t] = true;
            }
        }
    }
    for i in 0..PROGRAM_SIZE {
        if ops[i].kind != Cfround {
            continue;
        }
        let mut dead = false;
        for j in (i + 1)..PROGRAM_SIZE {
            if branch_targets[j] {
                break;
            }
            match ops[j].kind {
                Cfround => {
                    dead = true;
                    break;
                }
                Cbranch | FaddR | FaddM | FsubR | FsubM | FmulR | FdivM | FsqrtR => break,
                _ => {}
            }
        }
        if dead {
            ops[i].kind = Nop;
        }
    }

    // Compiler Pass 2: Early Dataset Prefetch Scheduling.
    // Find the last instruction that either branches (Cbranch) or writes integer registers rr[2] / rr[3].
    let (rr2, rr3) = (rr[2], rr[3]);
    let mut last_hazard: Option<usize> = None;
    for (i, op) in ops.iter().enumerate() {
        let writes_rr = match op.kind {
            Cbranch => true,
            IswapR => op.dst == rr2 || op.dst == rr3 || op.src == rr2 || op.src == rr3,
            IaddRs | IaddM | IsubR | IsubM | ImulR | ImulM | ImulhR | ImulhM | IsmulhR | IsmulhM | ImulRcp
            | InegR | IxorR | IxorM | IrorR | IrolR => op.dst == rr2 || op.dst == rr3,
            _ => false,
        };
        if writes_rr {
            last_hazard = Some(i);
        }
    }
    let early_prefetch_after = match last_hazard {
        Some(idx) if idx + 8 < PROGRAM_SIZE => Some(idx),
        None => Some(0),
        _ => None,
    };

    Decoded {
        ops, rr, e_mask, a,
        ma: rd32(p, 64) & 0x7fffffc0,
        mx: rd32(p, 80),
        dataset_offset: ((rd32(p, 104) & 0x7ffff) as u64) * 64,
        early_prefetch_after,
    }
}

// ---------- reference interpreter (also the fallback when no executable memory is available) ----------

#[inline(always)]
unsafe fn setcsr(v: u32) {
    let m = v;
    asm!("ldmxcsr [{0}]", in(reg) &m, options(nostack, readonly, preserves_flags));
}
#[inline(always)]
unsafe fn getcsr() -> u32 {
    let mut m = 0u32;
    asm!("stmxcsr [{0}]", in(reg) &mut m, options(nostack, preserves_flags));
    m
}
macro_rules! fop {
    ($name:ident, $ins:literal) => {
        #[inline(always)]
        unsafe fn $name(a: __m128d, b: __m128d) -> __m128d {
            let mut x = a;
            asm!(concat!($ins, " {0}, {1}"), inout(xmm_reg) x, in(xmm_reg) b, options(nostack, nomem, preserves_flags));
            x
        }
    };
}
fop!(f_add, "addpd");
fop!(f_sub, "subpd");
fop!(f_mul, "mulpd");
fop!(f_div, "divpd");
#[inline(always)]
unsafe fn f_sqrt(a: __m128d) -> __m128d {
    let mut x = a;
    asm!("sqrtpd {0}, {0}", inout(xmm_reg) x, options(nostack, nomem, preserves_flags));
    x
}

pub enum Src<'a> {
    Full(*const u8),
    Light(&'a Cache),
}

/// Run one decoded program on the context's register state (interpreter). Same contract as the JIT.
pub unsafe fn interp_run(dec: &Decoded, ctx: &mut JitCtx, src: &Src) {
    let sp = ctx.scratch as *mut u8;
    let saved = getcsr();
    setcsr(0x9FC0 | (ctx.fprc << 13));
    let mut r = ctx.r;
    let mut f = [_mm_setzero_pd(); 4];
    let mut e = [_mm_setzero_pd(); 4];
    let a: [__m128d; 4] = std::mem::transmute(ctx.a);
    let and_m: __m128d = std::mem::transmute(ctx.mask_and);
    let or_m: __m128d = std::mem::transmute(ctx.mask_or);
    let scal: __m128d = std::mem::transmute(ctx.scal);
    let mut ma = ctx.ma as u32;
    let mut mx = ctx.mx as u32;
    let mut sp0 = mx;
    let mut sp1 = ma;
    let ld64 = |off: u32| -> u64 { (sp.add(off as usize) as *const u64).read_unaligned() };
    let cvt = |off: u32| -> __m128d { _mm_cvtepi32_pd(_mm_loadl_epi64(sp.add(off as usize) as *const __m128i)) };
    let rr = dec.rr;
    for _ in 0..ctx.iter {
        let mix = r[rr[0] as usize] ^ r[rr[1] as usize];
        sp0 = (sp0 ^ mix as u32) & 0x1fffc0;
        sp1 = (sp1 ^ (mix >> 32) as u32) & 0x1fffc0;
        for i in 0..8 { r[i] ^= ld64(sp0 + 8 * i as u32); }
        for k in 0..4 {
            f[k] = cvt(sp1 + 8 * k as u32);
            e[k] = _mm_or_pd(_mm_and_pd(cvt(sp1 + 32 + 8 * k as u32), and_m), or_m);
        }
        let mut pc = 0usize;
        while pc < PROGRAM_SIZE {
            let o = &dec.ops[pc];
            let d = o.dst as usize;
            let s = o.src as usize;
            macro_rules! addr { ($base:expr) => { (($base) as u32).wrapping_add(o.imm as u32) & o.mask }; }
            macro_rules! maddr { () => { if o.zero_base { (o.imm as u32) & o.mask } else { addr!(r[s]) } }; }
            match o.kind {
                IaddRs => r[d] = r[d].wrapping_add(r[s] << o.aux).wrapping_add(if o.imm_used { o.imm } else { 0 }),
                IaddM => r[d] = r[d].wrapping_add(ld64(maddr!())),
                IsubR => r[d] = r[d].wrapping_sub(if o.use_imm { o.imm } else { r[s] }),
                IsubM => r[d] = r[d].wrapping_sub(ld64(maddr!())),
                ImulR => r[d] = r[d].wrapping_mul(if o.use_imm { o.imm } else { r[s] }),
                ImulM => r[d] = r[d].wrapping_mul(ld64(maddr!())),
                ImulhR => r[d] = ((r[d] as u128 * r[s] as u128) >> 64) as u64,
                ImulhM => r[d] = ((r[d] as u128 * ld64(maddr!()) as u128) >> 64) as u64,
                IsmulhR => r[d] = ((r[d] as i64 as i128 * r[s] as i64 as i128) >> 64) as u64,
                IsmulhM => r[d] = ((r[d] as i64 as i128 * ld64(maddr!()) as i64 as i128) >> 64) as u64,
                ImulRcp => r[d] = r[d].wrapping_mul(o.imm),
                InegR => r[d] = r[d].wrapping_neg(),
                IxorR => r[d] ^= if o.use_imm { o.imm } else { r[s] },
                IxorM => r[d] ^= ld64(maddr!()),
                IrorR => r[d] = r[d].rotate_right((if o.use_imm { o.imm } else { r[s] } & 63) as u32),
                IrolR => r[d] = r[d].rotate_left((if o.use_imm { o.imm } else { r[s] } & 63) as u32),
                IswapR => r.swap(d, s),
                FswapR => { if d < 4 { f[d] = _mm_shuffle_pd(f[d], f[d], 1); } else { e[d - 4] = _mm_shuffle_pd(e[d - 4], e[d - 4], 1); } }
                FaddR => f[d] = f_add(f[d], a[s]),
                FsubR => f[d] = f_sub(f[d], a[s]),
                FaddM => f[d] = f_add(f[d], cvt(addr!(r[s]))),
                FsubM => f[d] = f_sub(f[d], cvt(addr!(r[s]))),
                FscalR => f[d] = _mm_xor_pd(f[d], scal),
                FmulR => e[d] = f_mul(e[d], a[s]),
                FdivM => { let m = _mm_or_pd(_mm_and_pd(cvt(addr!(r[s])), and_m), or_m); e[d] = f_div(e[d], m); }
                FsqrtR => e[d] = f_sqrt(e[d]),
                Cbranch => {
                    r[d] = r[d].wrapping_add(o.imm);
                    if (r[d] as u32) & o.mask == 0 {
                        pc = (o.aux + 1) as usize;
                        continue;
                    }
                }
                Cfround => { let rc = (r[s].rotate_right(o.imm as u32) & 3) as u32; setcsr(0x9FC0 | (rc << 13)); }
                Istore => { (sp.add(addr!(r[d]) as usize) as *mut u64).write_unaligned(r[s]); }
                Nop => {}
            }
            pc += 1;
        }
        // end of iteration
        mx = (mx ^ r[rr[2] as usize] as u32 ^ r[rr[3] as usize] as u32) & 0x7fffffc0;
        match src {
            Src::Full(base) => {
                let p = base.add(ma as usize) as *const u64;
                for i in 0..8 { r[i] ^= p.add(i).read_unaligned(); }
            }
            Src::Light(c) => {
                let mut it = [0u64; 8];
                c.item((dec.dataset_offset + ma as u64) >> 6, &mut it);
                for i in 0..8 { r[i] ^= it[i]; }
            }
        }
        std::mem::swap(&mut mx, &mut ma);
        for i in 0..8 { (sp.add((sp1 + 8 * i as u32) as usize) as *mut u64).write_unaligned(r[i]); }
        for k in 0..4 {
            f[k] = _mm_xor_pd(f[k], e[k]);
            _mm_storeu_pd(sp.add((sp0 + 16 * k as u32) as usize) as *mut f64, f[k]);
        }
        sp0 = 0;
        sp1 = 0;
    }
    ctx.r = r;
    ctx.f = std::mem::transmute(f);
    ctx.e = std::mem::transmute(e);
    ctx.ma = ma as u64;
    ctx.mx = mx as u64;
    ctx.fprc = (getcsr() >> 13) & 3;
    setcsr(saved);
}

// ---------- the VM ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    Interp,
    Jit,
}

pub struct Vm {
    pub scratch: Region,
    pub ctx: Box<JitCtx>,
    pub engine: Engine,
    pj: Option<ProgJit>,
    dataset: *const u8,
    cache: Option<Arc<Cache>>,
    pub iterations: u32,
}
unsafe impl Send for Vm {}

impl Vm {
    /// `dataset`: Some(ptr) for full mode, else `cache` is required (light mode, interpreter only).
    pub fn new(engine: Engine, dataset: Option<*const u8>, cache: Option<Arc<Cache>>, wx: bool) -> Result<Vm, String> {
        Vm::with_opts(engine, dataset, cache, wx, Opts::default(), false)
    }

    pub fn with_opts(engine: Engine, dataset: Option<*const u8>, cache: Option<Arc<Cache>>, wx: bool, opts: Opts, large_scratch: bool) -> Result<Vm, String> {
        let scratch = Region::new(SCRATCH_BYTES, large_scratch).ok_or("scratchpad alloc failed")?;
        let ctx = Box::new(unsafe { std::mem::zeroed::<JitCtx>() });
        let mut engine = engine;
        if dataset.is_none() {
            engine = Engine::Interp; // light mode runs the interpreter; the dataset items are JIT-built
            if cache.is_none() {
                return Err("light mode needs a cache".into());
            }
        }
        let pj = if engine == Engine::Jit {
            Some(ProgJit::new(wx, opts).ok_or("no executable memory")?)
        } else {
            None
        };
        Ok(Vm { scratch, ctx, engine, pj, dataset: dataset.unwrap_or(std::ptr::null()), cache, iterations: ITERATIONS })
    }

    pub fn scratch_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.scratch.ptr(), SCRATCH_BYTES) }
    }

    /// Prepare the context for a program and run it (state r = 0, a from the program).
    pub fn run_program(&mut self, prog: &[u8]) {
        let dec = decode(prog);
        let ctx = &mut *self.ctx;
        ctx.r = [0; 8];
        ctx.a = unsafe { std::mem::transmute(dec.a) };
        ctx.ma = dec.ma as u64;
        ctx.mx = dec.mx as u64;
        ctx.scratch = self.scratch.ptr() as u64;
        ctx.iter = self.iterations;
        ctx.mask_and = [0x00ff_ffff_ffff_ffff; 2];
        ctx.mask_or = dec.e_mask;
        ctx.scal = [0x80F0_0000_0000_0000; 2];
        match self.engine {
            Engine::Jit => {
                ctx.dataset = self.dataset as u64 + dec.dataset_offset;
                let f = self.pj.as_mut().unwrap().patch_ds(&dec, ctx.dataset);
                unsafe { f(ctx as *mut JitCtx) };
            }
            Engine::Interp => {
                let src = if self.dataset.is_null() {
                    Src::Light(self.cache.as_ref().unwrap())
                } else {
                    Src::Full(unsafe { self.dataset.add(dec.dataset_offset as usize) })
                };
                unsafe { interp_run(&dec, ctx, &src) };
            }
        }
    }

    pub fn pack_regs(&self, out: &mut [u8; 256]) {
        pack_ctx(&self.ctx, out);
    }
}

pub fn pack_ctx(c: &JitCtx, out: &mut [u8; 256]) {
    {
        for i in 0..8 { out[i * 8..i * 8 + 8].copy_from_slice(&c.r[i].to_le_bytes()); }
        for k in 0..4 {
            for j in 0..2 {
                out[64 + k * 16 + j * 8..64 + k * 16 + j * 8 + 8].copy_from_slice(&c.f[k][j].to_bits().to_le_bytes());
                out[128 + k * 16 + j * 8..128 + k * 16 + j * 8 + 8].copy_from_slice(&c.e[k][j].to_bits().to_le_bytes());
                out[192 + k * 16 + j * 8..192 + k * 16 + j * 8 + 8].copy_from_slice(&c.a[k][j].to_bits().to_le_bytes());
            }
        }
    }
}

impl Vm {
    pub fn hash(&mut self, input: &[u8]) -> [u8; 32] {
        let mut state = blake2b64(input);
        let sp = unsafe { std::slice::from_raw_parts_mut(self.scratch.ptr(), SCRATCH_BYTES) };
        fill_aes_1rx4(&mut state, sp);
        self.ctx.fprc = 0;
        let mut prog = [0u8; PROGRAM_BYTES];
        let mut rf = [0u8; 256];
        for chain in 0..PROGRAM_COUNT {
            fill_aes_4rx4(&state, &mut prog);
            self.run_program(&prog);
            self.pack_regs(&mut rf);
            if chain < PROGRAM_COUNT - 1 {
                state = blake2b64(&rf);
            }
        }
        let mut a = [0u8; 64];
        hash_aes_1rx4(sp, &mut a);
        rf[192..].copy_from_slice(&a);
        blake2b32(&rf)
    }
}

/// Two hashes in flight on one thread: the JIT alternates one iteration of each program, so the dataset
/// prefetch of one hash is covered by the other hash's compute (hides memory latency, costs a second scratchpad).
pub struct Vm2 {
    scratch: [Region; 2],
    ctx: Box<PairCtx>,
    pj: ProgJit,
    dataset: *const u8,
    pub iterations: u32,
}
unsafe impl Send for Vm2 {}

fn setup_ctx(ctx: &mut JitCtx, dec: &Decoded, scratch: *mut u8, dataset: *const u8, iters: u32) {
    ctx.r = [0; 8];
    ctx.a = unsafe { std::mem::transmute(dec.a) };
    ctx.ma = dec.ma as u64;
    ctx.mx = dec.mx as u64;
    ctx.sp0 = dec.mx as u64;
    ctx.sp1 = dec.ma as u64;
    ctx.scratch = scratch as u64;
    ctx.iter = iters;
    ctx.dataset = dataset as u64 + dec.dataset_offset;
    ctx.mask_and = [0x00ff_ffff_ffff_ffff; 2];
    ctx.mask_or = dec.e_mask;
    ctx.scal = [0x80F0_0000_0000_0000; 2];
}

impl Vm2 {
    pub fn new(dataset: *const u8, wx: bool, opts: Opts, large_scratch: bool) -> Result<Vm2, String> {
        let s0 = Region::new(SCRATCH_BYTES, large_scratch).ok_or("scratchpad alloc failed")?;
        let s1 = Region::new(SCRATCH_BYTES, large_scratch).ok_or("scratchpad alloc failed")?;
        let ctx = Box::new(unsafe { std::mem::zeroed::<PairCtx>() });
        let pj = ProgJit::new(wx, opts).ok_or("no executable memory")?;
        Ok(Vm2 { scratch: [s0, s1], ctx, pj, dataset, iterations: ITERATIONS })
    }

    pub fn hash2(&mut self, input: [&[u8]; 2]) -> [[u8; 32]; 2] {
        let mut state = [blake2b64(input[0]), blake2b64(input[1])];
        for h in 0..2 {
            let sp = unsafe { std::slice::from_raw_parts_mut(self.scratch[h].ptr(), SCRATCH_BYTES) };
            fill_aes_1rx4(&mut state[h], sp);
        }
        self.ctx.a.mxcsr = 0x9FC0;
        self.ctx.b.mxcsr = 0x9FC0;
        let mut prog = [[0u8; PROGRAM_BYTES]; 2];
        let mut rf = [[0u8; 256]; 2];
        for chain in 0..PROGRAM_COUNT {
            fill_aes_4rx4(&state[0], &mut prog[0]);
            fill_aes_4rx4(&state[1], &mut prog[1]);
            let da = decode(&prog[0]);
            let db = decode(&prog[1]);
            setup_ctx(&mut self.ctx.a, &da, self.scratch[0].ptr(), self.dataset, self.iterations);
            setup_ctx(&mut self.ctx.b, &db, self.scratch[1].ptr(), self.dataset, self.iterations);
            let f = self.pj.patch_pair_ds(&da, &db, self.ctx.a.dataset, self.ctx.b.dataset);
            unsafe { f(&mut self.ctx.a as *mut JitCtx) };
            pack_ctx(&self.ctx.a, &mut rf[0]);
            pack_ctx(&self.ctx.b, &mut rf[1]);
            if chain < PROGRAM_COUNT - 1 {
                state[0] = blake2b64(&rf[0]);
                state[1] = blake2b64(&rf[1]);
            }
        }
        let mut out = [[0u8; 32]; 2];
        for h in 0..2 {
            let sp = unsafe { std::slice::from_raw_parts(self.scratch[h].ptr(), SCRATCH_BYTES) };
            let mut a = [0u8; 64];
            hash_aes_1rx4(sp, &mut a);
            rf[h][192..].copy_from_slice(&a);
            out[h] = blake2b32(&rf[h]);
        }
        out
    }
}
