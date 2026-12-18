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

/// Spec-literal program decode with NO compiler passes (used by the reference interpreter oracle).
pub fn decode_raw(p: &[u8]) -> Decoded {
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
    Decoded {
        ops,
        rr,
        e_mask,
        a,
        ma: rd32(p, 64) & 0x7fffffc0,
        mx: rd32(p, 80),
        dataset_offset: ((rd32(p, 104) & 0x7ffff) as u64) * 64,
        early_prefetch_after: None,
    }
}

/// Apply JIT optimization passes (dead-CFROUND elimination + early dataset prefetch scheduling).
pub fn optimize_decoded(dec: &mut Decoded) {
    // Compiler Pass 1: Dead Cfround Elimination.
    let mut branch_targets = [false; PROGRAM_SIZE + 1];
    for op in &dec.ops {
        if op.kind == Cbranch {
            let t = (op.aux + 1) as usize;
            if t <= PROGRAM_SIZE {
                branch_targets[t] = true;
            }
        }
    }
    for i in 0..PROGRAM_SIZE {
        if dec.ops[i].kind != Cfround {
            continue;
        }
        let mut dead = false;
        for j in (i + 1)..PROGRAM_SIZE {
            if branch_targets[j] {
                break;
            }
            match dec.ops[j].kind {
                Cfround => {
                    dead = true;
                    break;
                }
                Cbranch | FaddR | FaddM | FsubR | FsubM | FmulR | FdivM | FsqrtR => break,
                _ => {}
            }
        }
        if dead {
            dec.ops[i].kind = Nop;
        }
    }

    // Compiler Pass 2: Early Dataset Prefetch Scheduling.
    let (rr2, rr3) = (dec.rr[2], dec.rr[3]);
    let mut last_hazard: Option<usize> = None;
    for (i, op) in dec.ops.iter().enumerate() {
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
    dec.early_prefetch_after = match last_hazard {
        Some(idx) if idx + 8 < PROGRAM_SIZE => Some(idx),
        None => Some(0),
        _ => None,
    };
}

pub fn decode(p: &[u8]) -> Decoded {
    let mut dec = decode_raw(p);
    optimize_decoded(&mut dec);
    dec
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
    #[cfg(test)]
    Callback(&'a dyn Fn(u64) -> [u64; 8]),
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
            #[cfg(test)]
            Src::Callback(cb) => {
                let it = cb((dec.dataset_offset + ma as u64) >> 6);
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
    /// `Engine::Interp` intentionally uses pass-free `decode_raw` so differential testing verifies compiler passes too.
    pub fn run_program(&mut self, prog: &[u8]) {
        assert!(self.iterations > 0, "iterations must be >= 1");
        let dec = match self.engine {
            Engine::Jit => decode(prog),
            Engine::Interp => decode_raw(prog),
        };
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
        {
            let sp = unsafe { std::slice::from_raw_parts_mut(self.scratch.ptr(), SCRATCH_BYTES) };
            fill_aes_1rx4(&mut state, sp);
        }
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
        {
            let sp = unsafe { std::slice::from_raw_parts(self.scratch.ptr(), SCRATCH_BYTES) };
            hash_aes_1rx4(sp, &mut a);
        }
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
        assert!(self.iterations > 0, "iterations must be >= 1");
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
            unsafe { f((&mut *self.ctx as *mut PairCtx).cast::<JitCtx>()) };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::DATASET_BYTES;
    use crate::superscalar::{self, Blake2Generator};
    use crate::vectors::*;

    /// Sparse-committed 2.18 GiB virtual dataset for fast CI tests: reserves the 2.18 GiB address
    /// space with 0 bytes of physical commit and commits only the 4 KiB pages of items actually touched!
    struct SparseDataset {
        ptr: *mut u8,
        #[cfg(unix)]
        mapped_len: usize,
    }
    impl SparseDataset {
        fn new() -> Self {
            #[cfg(windows)]
            unsafe {
                use crate::mem::sys;
                let p = sys::VirtualAlloc(std::ptr::null_mut(), DATASET_BYTES, sys::MEM_RESERVE, sys::PAGE_READWRITE);
                assert!(!p.is_null(), "VirtualAlloc MEM_RESERVE 2.18 GiB failed");
                SparseDataset { ptr: p as *mut u8 }
            }
            #[cfg(unix)]
            unsafe {
                use crate::mem::unix;
                let mapped = (DATASET_BYTES + 4095) & !4095;
                let p = unix::mmap(
                    std::ptr::null_mut(),
                    mapped,
                    unix::PROT_READ | unix::PROT_WRITE,
                    unix::MAP_PRIVATE | unix::MAP_ANON,
                    -1,
                    0,
                );
                assert!(p != unix::MAP_FAILED && !p.is_null(), "mmap 2.18 GiB failed");
                SparseDataset { ptr: p as *mut u8, mapped_len: mapped }
            }
        }
        fn write_item(&self, idx: u64, words: &[u64; 8]) {
            let byte_off = idx as usize * 64;
            assert!(byte_off + 64 <= DATASET_BYTES);
            #[cfg(windows)]
            unsafe {
                use crate::mem::sys;
                let page_off = byte_off & !4095;
                let page_end = ((byte_off + 64 + 4095) & !4095).min(DATASET_BYTES);
                let ok = sys::VirtualAlloc(
                    self.ptr.add(page_off) as *mut _,
                    page_end - page_off,
                    sys::MEM_COMMIT,
                    sys::PAGE_READWRITE,
                );
                assert!(!ok.is_null(), "VirtualAlloc MEM_COMMIT page failed");
            }
            unsafe {
                std::ptr::copy_nonoverlapping(words.as_ptr() as *const u8, self.ptr.add(byte_off), 64);
            }
        }
        fn ptr(&self) -> *const u8 {
            self.ptr
        }
    }
    impl Drop for SparseDataset {
        fn drop(&mut self) {
            #[cfg(windows)]
            unsafe {
                crate::mem::sys::VirtualFree(self.ptr as *mut _, 0, crate::mem::sys::MEM_RELEASE);
            }
            #[cfg(unix)]
            unsafe {
                crate::mem::unix::munmap(self.ptr as *mut _, self.mapped_len);
            }
        }
    }

    fn splitmix_item(idx: u64) -> [u64; 8] {
        let mut out = [0u64; 8];
        for w in 0..8u64 {
            let mut z = (idx * 8 + w).wrapping_add(0x9e3779b97f4a7c15);
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
            out[w as usize] = z ^ (z >> 31);
        }
        out
    }

    /// Record dataset item indices read by one program run and populate them in `sparse` via `gen_item`.
    fn populate_program_items(prog: &[u8], sp_init: &[u8], fprc: u32, iters: u32, sparse: &SparseDataset, gen_item: impl Fn(u64) -> [u64; 8]) -> ([u8; 256], Vec<u8>, u32) {
        let dec = decode_raw(prog);
        let sp_reg = Region::new(SCRATCH_BYTES, false).unwrap();
        let sp_slice = unsafe { std::slice::from_raw_parts_mut(sp_reg.ptr(), SCRATCH_BYTES) };
        sp_slice.copy_from_slice(sp_init);
        let mut ctx: Box<JitCtx> = Box::new(unsafe { std::mem::zeroed() });
        ctx.r = [0; 8];
        ctx.a = unsafe { std::mem::transmute(dec.a) };
        ctx.ma = dec.ma as u64;
        ctx.mx = dec.mx as u64;
        ctx.scratch = sp_reg.ptr() as u64;
        ctx.iter = iters;
        ctx.fprc = fprc;
        ctx.mask_and = [0x00ff_ffff_ffff_ffff; 2];
        ctx.mask_or = dec.e_mask;
        ctx.scal = [0x80F0_0000_0000_0000; 2];
        let cb = |idx: u64| -> [u64; 8] {
            let words = gen_item(idx);
            sparse.write_item(idx, &words);
            words
        };
        unsafe {
            let src = Src::Callback(&cb);
            interp_run(&dec, &mut ctx, &src);
        }
        // Commit final prefetched item (`ctx.ma` holds post-swap next-iteration address)
        let final_idx = (dec.dataset_offset + ctx.ma) >> 6;
        let final_words = gen_item(final_idx);
        sparse.write_item(final_idx, &final_words);
        let mut rf = [0u8; 256];
        pack_ctx(&ctx, &mut rf);
        (rf, sp_slice.to_vec(), ctx.fprc)
    }

    /// Populate all dataset items accessed by a full 8-program RandomX hash of `input` using `cache`.
    fn populate_hash_items(input: &[u8], cache: &Cache, sparse: &SparseDataset) -> [u8; 32] {
        let mut state = blake2b64(input);
        let mut sp = vec![0u8; SCRATCH_BYTES];
        fill_aes_1rx4(&mut state, &mut sp);
        let mut fprc = 0u32;
        let mut prog = [0u8; PROGRAM_BYTES];
        let mut rf = [0u8; 256];
        for chain in 0..PROGRAM_COUNT {
            fill_aes_4rx4(&state, &mut prog);
            let (out_rf, out_sp, out_fprc) = populate_program_items(&prog, &sp, fprc, ITERATIONS, sparse, |idx| {
                let mut words = [0u64; 8];
                cache.item(idx, &mut words);
                words
            });
            rf = out_rf;
            sp = out_sp;
            fprc = out_fprc;
            if chain < PROGRAM_COUNT - 1 {
                state = blake2b64(&rf);
            }
        }
        let mut a = [0u8; 64];
        hash_aes_1rx4(&sp, &mut a);
        rf[192..].copy_from_slice(&a);
        blake2b32(&rf)
    }

    #[test]
    fn jit_and_vm2_match_raw_interpreter_across_rounding_modes_and_preserve_mxcsr() {
        if !has_aesni() { return; }
        let sparse = SparseDataset::new();
        let iters = 16u32;

        // Collect 16 diverse programs: 8 random + 4 where dead-CFROUND fires + 4 where early-prefetch fires
        let mut progs: Vec<[u8; PROGRAM_BYTES]> = Vec::with_capacity(16);
        let mut p = [0u8; PROGRAM_BYTES];
        for k in 0..8u64 {
            let st = blake2b64(&format!("ci-diff-{}", k).into_bytes());
            fill_aes_4rx4(&st, &mut p);
            progs.push(p);
        }
        let (mut got_cf, mut got_ep) = (0usize, 0usize);
        let mut scan = 0u64;
        while (got_cf < 4 || got_ep < 4) && scan < 20_000 {
            let st = blake2b64(&(scan ^ 0xC0FF_EE00_0000).to_le_bytes());
            scan += 1;
            fill_aes_4rx4(&st, &mut p);
            let raw_cf = (0..256).filter(|&i| p[128 + 8 * i] == 239).count();
            let opt = decode(&p);
            let opt_cf = opt.ops.iter().filter(|o| o.kind == Kind::Cfround).count();
            if got_cf < 4 && opt_cf < raw_cf {
                progs.push(p);
                got_cf += 1;
            } else if got_ep < 4 && opt.early_prefetch_after.is_some() {
                progs.push(p);
                got_ep += 1;
            }
        }

        let mut vj_variants: Vec<Vm> = vec![
            Vm::with_opts(Engine::Jit, Some(sparse.ptr()), None, true, Opts { swap_movs: true, mxcsr_skip: true, prefetch: 1 }, false).unwrap(),
            Vm::with_opts(Engine::Jit, Some(sparse.ptr()), None, false, Opts { swap_movs: false, mxcsr_skip: false, prefetch: 0 }, false).unwrap(),
            Vm::with_opts(Engine::Jit, Some(sparse.ptr()), None, true, Opts { swap_movs: true, mxcsr_skip: false, prefetch: 2 }, false).unwrap(),
            Vm::with_opts(Engine::Jit, Some(sparse.ptr()), None, false, Opts { swap_movs: false, mxcsr_skip: true, prefetch: 3 }, false).unwrap(),
        ];

        let mut sp_init = vec![0u8; SCRATCH_BYTES];
        for (idx, prog) in progs.iter().enumerate() {
            let mut st = blake2b64(&format!("ci-sp-{}", idx).into_bytes());
            fill_aes_1rx4(&mut st, &mut sp_init);
            for mode in 0..4u32 {
                let (exp_rf, exp_sp, exp_fprc) = populate_program_items(prog, &sp_init, mode, iters, &sparse, splitmix_item);
                let exp_sp_hash = blake2b32(&exp_sp);
                for (vi, vj) in vj_variants.iter_mut().enumerate() {
                    vj.scratch_slice().copy_from_slice(&sp_init);
                    vj.iterations = iters;
                    vj.ctx.fprc = mode;
                    vj.run_program(prog);
                    let mut got_rf = [0u8; 256];
                    vj.pack_regs(&mut got_rf);
                    assert_eq!(got_rf, exp_rf, "JIT variant {} reg mismatch on prog {} mode {}", vi, idx, mode);
                    assert_eq!(vj.ctx.fprc, exp_fprc, "JIT variant {} fprc mismatch on prog {} mode {}", vi, idx, mode);
                    assert_eq!(blake2b32(vj.scratch_slice()), exp_sp_hash, "JIT variant {} scratch mismatch on prog {} mode {}", vi, idx, mode);
                }
            }
        }

        // Also test Vm2 (2-way interleaved JIT) + caller MXCSR rounding-mode preservation!
        let in0 = b"vm2-diff-lane-0";
        let in1 = b"vm2-diff-lane-1";
        let mut vi = Vm::new(Engine::Interp, Some(sparse.ptr()), None, true).unwrap();
        vi.iterations = iters;
        // Materialize dataset items for full 8-program chains of in0 and in1 at `iters`
        for inp in [&in0[..], &in1[..]] {
            let mut state = blake2b64(inp);
            let mut sp = vec![0u8; SCRATCH_BYTES];
            fill_aes_1rx4(&mut state, &mut sp);
            let mut fprc = 0u32;
            let mut pr = [0u8; PROGRAM_BYTES];
            for ch in 0..PROGRAM_COUNT {
                fill_aes_4rx4(&state, &mut pr);
                let (rf, out_sp, out_fp) = populate_program_items(&pr, &sp, fprc, iters, &sparse, splitmix_item);
                sp = out_sp;
                fprc = out_fp;
                if ch < PROGRAM_COUNT - 1 { state = blake2b64(&rf); }
            }
        }
        let h0_exp = vi.hash(in0);
        let h1_exp = vi.hash(in1);

        let mut vj1 = Vm::new(Engine::Jit, Some(sparse.ptr()), None, true).unwrap();
        vj1.iterations = iters;
        let mut vj2 = Vm2::new(sparse.ptr(), true, Opts::default(), false).unwrap();
        vj2.iterations = iters;

        // Set non-default caller MXCSR (round toward -inf = 0x2000) and verify both Vm and Vm2 preserve it!
        unsafe {
            let orig_csr = getcsr();
            let custom_csr = (orig_csr & !(3 << 13)) | (1 << 13);
            setcsr(custom_csr);
            let got0 = vj1.hash(in0);
            let after_v1 = getcsr();
            let pair_got = vj2.hash2([in0, in1]);
            let after_v2 = getcsr();
            setcsr(orig_csr);
            assert_eq!(after_v1 & (3 << 13), custom_csr & (3 << 13), "Vm::hash clobbered caller MXCSR rounding mode");
            assert_eq!(after_v2 & (3 << 13), custom_csr & (3 << 13), "Vm2::hash2 clobbered caller MXCSR rounding mode");
            assert_eq!(got0, h0_exp, "Vm::hash != Interp");
            assert_eq!(pair_got[0], h0_exp, "Vm2 lane 0 != Interp");
            assert_eq!(pair_got[1], h1_exp, "Vm2 lane 1 != Interp");
        }
    }

    #[test]
    fn official_randomx_vectors_light_and_jit() {
        if !has_aesni() { return; }
        // 1. Official "test key 000": Argon2d cache words, SuperscalarHash dataset items (ItemJit vs ref),
        // light-mode end-to-end hashes a, b, c, AND full x86-64 JIT + Vm2 hash2 on official vector a!
        let cache0 = Arc::new(Cache::new(b"test key 000", false).expect("cache 000"));
        let words = cache0.words();
        for (idx, exp) in CACHE_WORDS_000 {
            assert_eq!(words[idx], exp, "Argon2d cache word {} mismatch", idx);
        }
        for (idx, exp) in DATASET_ITEMS_000 {
            let mut got = [0u64; 8];
            cache0.item(idx, &mut got);
            assert_eq!(got[0], exp, "ItemJit dataset item {} word 0 mismatch", idx);
            let ref_item = superscalar::init_dataset_item_ref(words, &cache0.progs, idx);
            assert_eq!(got, ref_item, "ItemJit != ref interpreter at item {}", idx);
        }

        let mut vm_light = Vm::new(Engine::Interp, None, Some(cache0.clone()), true).unwrap();
        for v in HASH_VECTORS.iter().filter(|v| v.key == "test key 000") {
            let h = hex(&vm_light.hash(&input_of(v)));
            assert_eq!(h, v.hash, "official RandomX vector {} light/interp mismatch", v.name);
        }

        // Materialize sparse dataset for official vector "a" and verify x86-64 Vm(Jit) + Vm2(hash2)!
        let sparse_a = SparseDataset::new();
        let vec_a = &HASH_VECTORS[0];
        let h_a_raw = populate_hash_items(vec_a.input, &cache0, &sparse_a);
        assert_eq!(hex(&h_a_raw), vec_a.hash, "raw interpreter vector a mismatch");
        let mut vm_jit = Vm::new(Engine::Jit, Some(sparse_a.ptr()), None, true).unwrap();
        assert_eq!(hex(&vm_jit.hash(vec_a.input)), vec_a.hash, "full x86-64 JIT vector a mismatch");
        let mut vm2_jit = Vm2::new(sparse_a.ptr(), true, Opts::default(), false).unwrap();
        let pair_a = vm2_jit.hash2([vec_a.input, vec_a.input]);
        assert_eq!(hex(&pair_a[0]), vec_a.hash, "Vm2 lane 0 vector a mismatch");
        assert_eq!(hex(&pair_a[1]), vec_a.hash, "Vm2 lane 1 vector a mismatch");
        drop(sparse_a);
        drop(cache0);

        // 2. Official tevador "Hash test 1f (ISUB_R edge case)" (31-byte binary key) in light AND x86-64 JIT!
        let key_1f = unhex(KEY_1F_HEX);
        let in_1f = unhex(INPUT_1F_HEX);
        let cache_1f = Arc::new(Cache::new(&key_1f, false).expect("cache 1f"));
        let sparse_1f = SparseDataset::new();
        let h_1f_raw = populate_hash_items(&in_1f, &cache_1f, &sparse_1f);
        assert_eq!(hex(&h_1f_raw), HASH_1F, "vector 1f raw/light mismatch");
        let mut vm_1f_jit = Vm::new(Engine::Jit, Some(sparse_1f.ptr()), None, true).unwrap();
        assert_eq!(hex(&vm_1f_jit.hash(&in_1f)), HASH_1F, "vector 1f x86-64 JIT mismatch");
    }

    #[test]
    fn decode_raw_preserves_dead_cfround_while_decode_eliminates() {
        let mut prog = [0u8; PROGRAM_BYTES];
        // Bytecode opcode 239 maps to Cfround (FREQ sum before Cfround = 239, FREQ[Cfround] = 1).
        // Op 0: Cfround; Op 1: IaddRs (opcode 0); Op 2: Cfround (opcode 239); Op 3: FaddR (opcode 140).
        prog[128] = 239;
        prog[128 + 8] = 0;
        prog[128 + 16] = 239;
        prog[128 + 24] = 140;

        let raw = decode_raw(&prog);
        let opt = decode(&prog);
        assert_eq!(raw.ops[0].kind, Kind::Cfround, "decode_raw must NOT eliminate dead Cfround");
        assert_eq!(raw.ops[2].kind, Kind::Cfround);
        assert_eq!(opt.ops[0].kind, Kind::Nop, "decode must eliminate dead Cfround");
        assert_eq!(opt.ops[2].kind, Kind::Cfround);
    }

    #[test]
    fn superscalar_generator_and_reciprocals_match_official_vectors() {
        for (d, e) in RECIPROCALS {
            assert_eq!(superscalar::reciprocal(d), e, "reciprocal mismatch for {}", d);
        }
        let mut gen = Blake2Generator::new(b"test key 000", 0);
        for (idx, expected) in SS_PROG_HASHES_000.iter().enumerate() {
            let p = superscalar::generate(&mut gen);
            let mut buf = Vec::with_capacity(p.instrs.len() * 8);
            for ins in &p.instrs {
                buf.push(ins.opcode as u8);
                buf.push(ins.dst);
                buf.push(ins.src);
                buf.push(ins.mod_);
                buf.extend_from_slice(&ins.imm32.to_le_bytes());
            }
            assert_eq!(hex(&blake2b32(&buf)), *expected, "SuperscalarHash program {} mismatch", idx);
        }
    }
}
