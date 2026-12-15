//! A tiny x86-64 machine code assembler: only the instruction forms the RandomX JITs need.
//! Registers are numbered 0..15 (rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi, r8..r15); xmm 0..15.

pub const RAX: u8 = 0;
pub const RCX: u8 = 1;
pub const RDX: u8 = 2;
pub const RBX: u8 = 3;
pub const RSP: u8 = 4;
pub const RBP: u8 = 5;
pub const RSI: u8 = 6;
pub const RDI: u8 = 7;

/// Memory operand: [base + index*scale + disp].
#[derive(Clone, Copy)]
pub struct Mem {
    pub base: u8,
    pub index: Option<(u8, u8)>, // (reg, scale 1/2/4/8)
    pub disp: i32,
}
pub fn mem(base: u8, disp: i32) -> Mem {
    Mem { base, index: None, disp }
}
pub fn memx(base: u8, index: u8, scale: u8, disp: i32) -> Mem {
    Mem { base, index: Some((index, scale)), disp }
}

#[derive(Clone, Copy)]
pub enum Rm {
    R(u8),
    M(Mem),
}

#[derive(Default)]
pub struct Asm {
    pub buf: Vec<u8>,
}

impl Asm {
    pub fn new() -> Asm {
        Asm { buf: Vec::with_capacity(16384) }
    }
    pub fn pos(&self) -> usize {
        self.buf.len()
    }
    pub fn clear(&mut self) {
        self.buf.clear();
    }
    #[inline(always)]
    fn b(&mut self, x: u8) {
        self.buf.push(x);
    }
    #[inline(always)]
    fn d32(&mut self, x: i32) {
        self.buf.extend_from_slice(&x.to_le_bytes());
    }

    /// Generic instruction: [prefix] [REX] opcode... modrm [sib] [disp].
    fn emit(&mut self, prefix: Option<u8>, w: bool, opc: &[u8], reg: u8, rm: Rm, byte_reg: bool) {
        if let Some(p) = prefix {
            self.b(p);
        }
        let (x, bb) = match rm {
            Rm::R(r) => (0u8, r >> 3),
            Rm::M(m) => (m.index.map_or(0, |(i, _)| i >> 3), m.base >> 3),
        };
        let rex = 0x40 | ((w as u8) << 3) | ((reg >> 3) << 2) | (x << 1) | bb;
        let need_rex = rex != 0x40 || (byte_reg && (reg >= 4 || matches!(rm, Rm::R(r) if r >= 4)));
        if need_rex {
            self.b(rex);
        }
        for &o in opc {
            self.b(o);
        }
        match rm {
            Rm::R(r) => self.b(0xC0 | ((reg & 7) << 3) | (r & 7)),
            Rm::M(m) => {
                let base = m.base & 7;
                let (mode, disp8) = if m.disp == 0 && base != 5 {
                    (0u8, false)
                } else if (-128..=127).contains(&m.disp) {
                    (1u8, true)
                } else {
                    (2u8, false)
                };
                let need_sib = m.index.is_some() || base == 4;
                self.b((mode << 6) | ((reg & 7) << 3) | if need_sib { 4 } else { base });
                if need_sib {
                    let (idx, sc) = m.index.unwrap_or((4, 1));
                    assert!(m.index.is_none() || idx != 4, "rsp cannot be an index");
                    let ss = match sc {
                        1 => 0,
                        2 => 1,
                        4 => 2,
                        8 => 3,
                        _ => panic!("bad scale"),
                    };
                    self.b((ss << 6) | ((idx & 7) << 3) | base);
                }
                if mode == 1 {
                    let _ = disp8;
                    self.b(m.disp as i8 as u8);
                } else if mode == 2 {
                    self.d32(m.disp);
                }
            }
        }
    }

    // ---- integer moves ----
    pub fn mov_rr(&mut self, dst: u8, src: u8) {
        self.emit(None, true, &[0x8B], dst, Rm::R(src), false);
    }
    pub fn mov_rr32(&mut self, dst: u8, src: u8) {
        self.emit(None, false, &[0x8B], dst, Rm::R(src), false);
    }
    pub fn mov_ri64(&mut self, dst: u8, imm: u64) {
        if imm <= u32::MAX as u64 {
            self.mov_ri32(dst, imm as u32);
        } else if (imm as i64) >= i32::MIN as i64 && (imm as i64) < 0 {
            // mov r/m64, imm32 sign-extended
            self.emit(None, true, &[0xC7], 0, Rm::R(dst), false);
            self.d32(imm as i64 as i32);
        } else {
            self.b(0x48 | (dst >> 3));
            self.b(0xB8 | (dst & 7));
            self.buf.extend_from_slice(&imm.to_le_bytes());
        }
    }
    pub fn mov_ri32(&mut self, dst: u8, imm: u32) {
        if dst >= 8 {
            self.b(0x41);
        }
        self.b(0xB8 | (dst & 7));
        self.buf.extend_from_slice(&imm.to_le_bytes());
    }
    pub fn load64(&mut self, dst: u8, m: Mem) {
        self.emit(None, true, &[0x8B], dst, Rm::M(m), false);
    }
    pub fn load32(&mut self, dst: u8, m: Mem) {
        self.emit(None, false, &[0x8B], dst, Rm::M(m), false);
    }
    pub fn store64(&mut self, m: Mem, src: u8) {
        self.emit(None, true, &[0x89], src, Rm::M(m), false);
    }
    pub fn store32(&mut self, m: Mem, src: u8) {
        self.emit(None, false, &[0x89], src, Rm::M(m), false);
    }
    pub fn lea32(&mut self, dst: u8, m: Mem) {
        self.emit(None, false, &[0x8D], dst, Rm::M(m), false);
    }
    pub fn lea64(&mut self, dst: u8, m: Mem) {
        self.emit(None, true, &[0x8D], dst, Rm::M(m), false);
    }
    pub fn xchg_rr(&mut self, a: u8, b: u8) {
        self.emit(None, true, &[0x87], a, Rm::R(b), false);
    }

    // ---- ALU: op in {0 add, 1 or, 4 and, 5 sub, 6 xor} ----
    fn alu_rr(&mut self, op: u8, w: bool, dst: u8, src: u8) {
        self.emit(None, w, &[(op << 3) | 3], dst, Rm::R(src), false);
    }
    fn alu_rm(&mut self, op: u8, w: bool, dst: u8, m: Mem) {
        self.emit(None, w, &[(op << 3) | 3], dst, Rm::M(m), false);
    }
    fn alu_ri(&mut self, op: u8, w: bool, dst: u8, imm: i32) {
        if (-128..=127).contains(&imm) {
            self.emit(None, w, &[0x83], op, Rm::R(dst), false);
            self.b(imm as i8 as u8);
        } else {
            self.emit(None, w, &[0x81], op, Rm::R(dst), false);
            self.d32(imm);
        }
    }
    pub fn add_rr(&mut self, d: u8, s: u8) { self.alu_rr(0, true, d, s) }
    pub fn sub_rr(&mut self, d: u8, s: u8) { self.alu_rr(5, true, d, s) }
    pub fn xor_rr(&mut self, d: u8, s: u8) { self.alu_rr(6, true, d, s) }
    pub fn xor_rr32(&mut self, d: u8, s: u8) { self.alu_rr(6, false, d, s) }
    pub fn and_rr32(&mut self, d: u8, s: u8) { self.alu_rr(4, false, d, s) }
    pub fn add_rm(&mut self, d: u8, m: Mem) { self.alu_rm(0, true, d, m) }
    pub fn sub_rm(&mut self, d: u8, m: Mem) { self.alu_rm(5, true, d, m) }
    pub fn xor_rm(&mut self, d: u8, m: Mem) { self.alu_rm(6, true, d, m) }
    pub fn xor_rm32(&mut self, d: u8, m: Mem) { self.alu_rm(6, false, d, m) }
    pub fn add_ri(&mut self, d: u8, imm: i32) { self.alu_ri(0, true, d, imm) }
    pub fn sub_ri(&mut self, d: u8, imm: i32) { self.alu_ri(5, true, d, imm) }
    pub fn xor_ri(&mut self, d: u8, imm: i32) { self.alu_ri(6, true, d, imm) }
    pub fn and_ri32(&mut self, d: u8, imm: i32) { self.alu_ri(4, false, d, imm) }
    pub fn or_ri32(&mut self, d: u8, imm: i32) { self.alu_ri(1, false, d, imm) }
    pub fn add_ri32(&mut self, d: u8, imm: i32) { self.alu_ri(0, false, d, imm) }
    pub fn xor_ri32(&mut self, d: u8, imm: i32) { self.alu_ri(6, false, d, imm) }
    pub fn sub_ri64_rsp(&mut self, imm: i32) { self.alu_ri(5, true, RSP, imm) }
    pub fn add_ri64_rsp(&mut self, imm: i32) { self.alu_ri(0, true, RSP, imm) }
    pub fn test_ri64(&mut self, r: u8, imm: i32) {
        self.emit(None, true, &[0xF7], 0, Rm::R(r), false);
        self.d32(imm);
    }
    pub fn imul_rr(&mut self, d: u8, s: u8) {
        self.emit(None, true, &[0x0F, 0xAF], d, Rm::R(s), false);
    }
    pub fn imul_rm(&mut self, d: u8, m: Mem) {
        self.emit(None, true, &[0x0F, 0xAF], d, Rm::M(m), false);
    }
    pub fn imul_rri(&mut self, d: u8, s: u8, imm: i32) {
        self.emit(None, true, &[0x69], d, Rm::R(s), false);
        self.d32(imm);
    }
    pub fn mul_r(&mut self, s: u8) { self.emit(None, true, &[0xF7], 4, Rm::R(s), false) }
    pub fn mul_m(&mut self, m: Mem) { self.emit(None, true, &[0xF7], 4, Rm::M(m), false) }
    pub fn imul1_r(&mut self, s: u8) { self.emit(None, true, &[0xF7], 5, Rm::R(s), false) }
    pub fn imul1_m(&mut self, m: Mem) { self.emit(None, true, &[0xF7], 5, Rm::M(m), false) }
    pub fn neg(&mut self, r: u8) { self.emit(None, true, &[0xF7], 3, Rm::R(r), false) }
    pub fn ror_ri(&mut self, r: u8, n: u8) {
        self.emit(None, true, &[0xC1], 1, Rm::R(r), false);
        self.b(n);
    }
    pub fn rol_ri(&mut self, r: u8, n: u8) {
        self.emit(None, true, &[0xC1], 0, Rm::R(r), false);
        self.b(n);
    }
    pub fn ror_cl(&mut self, r: u8) { self.emit(None, true, &[0xD3], 1, Rm::R(r), false) }
    pub fn rol_cl(&mut self, r: u8) { self.emit(None, true, &[0xD3], 0, Rm::R(r), false) }
    pub fn shl_ri32(&mut self, r: u8, n: u8) {
        self.emit(None, false, &[0xC1], 4, Rm::R(r), false);
        self.b(n);
    }
    pub fn shr_ri64(&mut self, r: u8, n: u8) {
        self.emit(None, true, &[0xC1], 5, Rm::R(r), false);
        self.b(n);
    }
    pub fn push(&mut self, r: u8) {
        if r >= 8 {
            self.b(0x41);
        }
        self.b(0x50 | (r & 7));
    }
    pub fn pop(&mut self, r: u8) {
        if r >= 8 {
            self.b(0x41);
        }
        self.b(0x58 | (r & 7));
    }
    pub fn ret(&mut self) { self.b(0xC3) }
    pub fn dec_m32(&mut self, m: Mem) { self.emit(None, false, &[0xFF], 1, Rm::M(m), false) }
    pub fn prefetcht0(&mut self, m: Mem) { self.emit(None, false, &[0x0F, 0x18], 1, Rm::M(m), false) }

    /// jcc rel32 to an absolute offset inside this buffer (backward or already known); returns nothing.
    pub fn jcc_to(&mut self, cc: u8, target: usize) {
        self.b(0x0F);
        self.b(0x80 | cc);
        let rel = target as i64 - (self.pos() as i64 + 4);
        self.d32(rel as i32);
    }
    /// jmp rel32 to an absolute address `target`, where this buffer will live at address `base`.
    pub fn jmp_abs(&mut self, target: i64, base: i64) {
        self.b(0xE9);
        let rel = target - (base + self.pos() as i64 + 4);
        self.d32(rel as i32);
    }
    pub fn jmp_fwd(&mut self) -> usize {
        self.b(0xE9);
        self.d32(0);
        self.pos()
    }
    pub fn cmp_rm32(&mut self, r: u8, m: Mem) { self.alu_rm(7, false, r, m) }
    /// Prefetch with hint 0 = NTA, 1 = T0, 2 = T1, 3 = T2.
    pub fn prefetch_hint(&mut self, m: Mem, hint: u8) { self.emit(None, false, &[0x0F, 0x18], hint, Rm::M(m), false) }
    /// Forward conditional jump with a placeholder displacement; returns the patch position.
    pub fn jcc_fwd(&mut self, cc: u8) -> usize {
        self.b(0x0F);
        self.b(0x80 | cc);
        self.d32(0);
        self.pos()
    }
    /// Make the forward jump recorded at `at` land on the current position.
    pub fn patch_here(&mut self, at: usize) {
        let rel = (self.pos() - at) as i32;
        self.buf[at - 4..at].copy_from_slice(&rel.to_le_bytes());
    }
    pub const JZ: u8 = 4;
    pub const JE: u8 = 4;
    pub const JNZ: u8 = 5;

    // ---- SSE ----
    fn sse(&mut self, prefix: Option<u8>, opc: u8, reg: u8, rm: Rm) {
        self.emit(prefix, false, &[0x0F, opc], reg, rm, false);
    }
    pub fn addpd(&mut self, d: u8, s: u8) { self.sse(Some(0x66), 0x58, d, Rm::R(s)) }
    pub fn subpd(&mut self, d: u8, s: u8) { self.sse(Some(0x66), 0x5C, d, Rm::R(s)) }
    pub fn mulpd(&mut self, d: u8, s: u8) { self.sse(Some(0x66), 0x59, d, Rm::R(s)) }
    pub fn divpd(&mut self, d: u8, s: u8) { self.sse(Some(0x66), 0x5E, d, Rm::R(s)) }
    pub fn sqrtpd(&mut self, d: u8, s: u8) { self.sse(Some(0x66), 0x51, d, Rm::R(s)) }
    pub fn xorpd(&mut self, d: u8, s: u8) { self.sse(Some(0x66), 0x57, d, Rm::R(s)) }
    pub fn andps(&mut self, d: u8, s: u8) { self.sse(None, 0x54, d, Rm::R(s)) }
    pub fn orps(&mut self, d: u8, s: u8) { self.sse(None, 0x56, d, Rm::R(s)) }
    pub fn movaps_rr(&mut self, d: u8, s: u8) { self.sse(None, 0x28, d, Rm::R(s)) }
    pub fn movaps_load(&mut self, d: u8, m: Mem) { self.sse(None, 0x28, d, Rm::M(m)) }
    pub fn movaps_store(&mut self, m: Mem, s: u8) { self.sse(None, 0x29, s, Rm::M(m)) }
    pub fn movups_store(&mut self, m: Mem, s: u8) { self.sse(None, 0x11, s, Rm::M(m)) }
    pub fn cvtdq2pd_m(&mut self, d: u8, m: Mem) { self.sse(Some(0xF3), 0xE6, d, Rm::M(m)) }
    pub fn shufpd_swap(&mut self, d: u8) {
        self.sse(Some(0x66), 0xC6, d, Rm::R(d));
        self.b(1);
    }
    pub fn ldmxcsr(&mut self, m: Mem) { self.emit(None, false, &[0x0F, 0xAE], 2, Rm::M(m), false) }
    pub fn stmxcsr(&mut self, m: Mem) { self.emit(None, false, &[0x0F, 0xAE], 3, Rm::M(m), false) }
}
