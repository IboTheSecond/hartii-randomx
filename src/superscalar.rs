//! SuperscalarHash: program generator (RandomX specification section 6), reference interpreter,
//! and dataset item construction. The x86-64 JIT for these programs lives in `jit.rs`.
use crate::blake2b::blake2b;

pub const ISUB_R: i32 = 0;
pub const IXOR_R: i32 = 1;
pub const IADD_RS: i32 = 2;
pub const IMUL_R: i32 = 3;
pub const IROR_C: i32 = 4;
pub const IADD_C7: i32 = 5;
pub const IXOR_C7: i32 = 6;
pub const IADD_C8: i32 = 7;
pub const IXOR_C8: i32 = 8;
pub const IADD_C9: i32 = 9;
pub const IXOR_C9: i32 = 10;
pub const IMULH_R: i32 = 11;
pub const ISMULH_R: i32 = 12;
pub const IMUL_RCP: i32 = 13;
pub const INVALID: i32 = -1;

pub struct Blake2Generator {
    data: [u8; 64],
    idx: usize,
}

impl Blake2Generator {
    pub fn new(seed: &[u8], nonce: u32) -> Self {
        let mut data = [0u8; 64];
        let n = seed.len().min(60);
        data[..n].copy_from_slice(&seed[..n]);
        data[60..64].copy_from_slice(&nonce.to_le_bytes());
        Blake2Generator { data, idx: 64 }
    }
    fn check(&mut self, n: usize) {
        if self.idx + n > 64 {
            let mut out = [0u8; 64];
            blake2b(&mut out, &self.data);
            self.data = out;
            self.idx = 0;
        }
    }
    pub fn get_byte(&mut self) -> u8 {
        self.check(1);
        let v = self.data[self.idx];
        self.idx += 1;
        v
    }
    pub fn get_u32(&mut self) -> u32 {
        self.check(4);
        let v = u32::from_le_bytes(self.data[self.idx..self.idx + 4].try_into().unwrap());
        self.idx += 4;
        v
    }
}

const P0: u8 = 1;
const P1: u8 = 2;
const P5: u8 = 4;
const P01: u8 = 3;
const P05: u8 = 5;
const P015: u8 = 7;

#[derive(Clone, Copy)]
struct MacroOp {
    size: i32,
    latency: i32,
    uop1: u8,
    uop2: u8,
    dependent: bool,
}
const fn mop(size: i32, latency: i32, uop1: u8, uop2: u8, dependent: bool) -> MacroOp {
    MacroOp { size, latency, uop1, uop2, dependent }
}
const ADD_RR: MacroOp = mop(3, 1, P015, 0, false);
const SUB_RR: MacroOp = mop(3, 1, P015, 0, false);
const XOR_RR: MacroOp = mop(3, 1, P015, 0, false);
const IMUL_R_M: MacroOp = mop(3, 4, P1, P5, false);
const MUL_R_M: MacroOp = mop(3, 4, P1, P5, false);
const MOV_RR: MacroOp = mop(3, 0, 0, 0, false);
const LEA_SIB: MacroOp = mop(4, 1, P01, 0, false);
const IMUL_RR: MacroOp = mop(4, 3, P1, 0, false);
const IMUL_RR_DEP: MacroOp = mop(4, 3, P1, 0, true);
const ROR_RI: MacroOp = mop(4, 1, P05, 0, false);
const ADD_RI: MacroOp = mop(7, 1, P015, 0, false);
const XOR_RI: MacroOp = mop(7, 1, P015, 0, false);
const MOV_RI64: MacroOp = mop(10, 1, P015, 0, false);

#[derive(Clone, Copy)]
struct InstrInfo {
    ty: i32,
    ops: &'static [MacroOp],
    src_op: i32,
    result_op: i32,
    dst_op: i32,
}
static I_ISUB_R: InstrInfo = InstrInfo { ty: ISUB_R, ops: &[SUB_RR], src_op: 0, result_op: 0, dst_op: 0 };
static I_IXOR_R: InstrInfo = InstrInfo { ty: IXOR_R, ops: &[XOR_RR], src_op: 0, result_op: 0, dst_op: 0 };
static I_IADD_RS: InstrInfo = InstrInfo { ty: IADD_RS, ops: &[LEA_SIB], src_op: 0, result_op: 0, dst_op: 0 };
static I_IMUL_R: InstrInfo = InstrInfo { ty: IMUL_R, ops: &[IMUL_RR], src_op: 0, result_op: 0, dst_op: 0 };
static I_IROR_C: InstrInfo = InstrInfo { ty: IROR_C, ops: &[ROR_RI], src_op: -1, result_op: 0, dst_op: 0 };
static I_IADD_C7: InstrInfo = InstrInfo { ty: IADD_C7, ops: &[ADD_RI], src_op: -1, result_op: 0, dst_op: 0 };
static I_IXOR_C7: InstrInfo = InstrInfo { ty: IXOR_C7, ops: &[XOR_RI], src_op: -1, result_op: 0, dst_op: 0 };
static I_IADD_C8: InstrInfo = InstrInfo { ty: IADD_C8, ops: &[ADD_RI], src_op: -1, result_op: 0, dst_op: 0 };
static I_IXOR_C8: InstrInfo = InstrInfo { ty: IXOR_C8, ops: &[XOR_RI], src_op: -1, result_op: 0, dst_op: 0 };
static I_IADD_C9: InstrInfo = InstrInfo { ty: IADD_C9, ops: &[ADD_RI], src_op: -1, result_op: 0, dst_op: 0 };
static I_IXOR_C9: InstrInfo = InstrInfo { ty: IXOR_C9, ops: &[XOR_RI], src_op: -1, result_op: 0, dst_op: 0 };
static I_IMULH_R: InstrInfo = InstrInfo { ty: IMULH_R, ops: &[MOV_RR, MUL_R_M, MOV_RR], src_op: 1, result_op: 1, dst_op: 0 };
static I_ISMULH_R: InstrInfo = InstrInfo { ty: ISMULH_R, ops: &[MOV_RR, IMUL_R_M, MOV_RR], src_op: 1, result_op: 1, dst_op: 0 };
static I_IMUL_RCP: InstrInfo = InstrInfo { ty: IMUL_RCP, ops: &[MOV_RI64, IMUL_RR_DEP], src_op: -1, result_op: 1, dst_op: 1 };
static I_NOP: InstrInfo = InstrInfo { ty: INVALID, ops: &[], src_op: 0, result_op: 0, dst_op: 0 };

struct DecodeBuffer {
    index: i32,
    counts: &'static [i32],
}
static B484: DecodeBuffer = DecodeBuffer { index: 0, counts: &[4, 8, 4] };
static B7333: DecodeBuffer = DecodeBuffer { index: 1, counts: &[7, 3, 3, 3] };
static B3733: DecodeBuffer = DecodeBuffer { index: 2, counts: &[3, 7, 3, 3] };
static B493: DecodeBuffer = DecodeBuffer { index: 3, counts: &[4, 9, 3] };
static B4444: DecodeBuffer = DecodeBuffer { index: 4, counts: &[4, 4, 4, 4] };
static B3310: DecodeBuffer = DecodeBuffer { index: 5, counts: &[3, 3, 10] };
static DEFAULT_BUFFERS: [&DecodeBuffer; 4] = [&B484, &B7333, &B3733, &B493];

fn fetch_next(instr_type: i32, cycle: i32, mul_count: i32, gen: &mut Blake2Generator) -> &'static DecodeBuffer {
    if instr_type == IMULH_R || instr_type == ISMULH_R {
        return &B3310;
    }
    if mul_count < cycle + 1 {
        return &B4444;
    }
    if instr_type == IMUL_RCP {
        return if gen.get_byte() & 1 != 0 { &B484 } else { &B493 };
    }
    DEFAULT_BUFFERS[(gen.get_byte() & 3) as usize]
}

static SLOT_3: [&InstrInfo; 2] = [&I_ISUB_R, &I_IXOR_R];
static SLOT_3L: [&InstrInfo; 4] = [&I_ISUB_R, &I_IXOR_R, &I_IMULH_R, &I_ISMULH_R];
static SLOT_4: [&InstrInfo; 2] = [&I_IROR_C, &I_IADD_RS];
static SLOT_7: [&InstrInfo; 2] = [&I_IXOR_C7, &I_IADD_C7];
static SLOT_8: [&InstrInfo; 2] = [&I_IXOR_C8, &I_IADD_C8];
static SLOT_9: [&InstrInfo; 2] = [&I_IXOR_C9, &I_IADD_C9];

const REG_NEEDS_DISPLACEMENT: i32 = 5;

#[derive(Clone, Copy)]
struct RegInfo {
    latency: i32,
    last_op_group: i32,
    last_op_par: i64,
}

struct SsInstr {
    info: &'static InstrInfo,
    src: i32,
    dst: i32,
    mod_: u32,
    imm32: u32,
    op_group: i32,
    op_group_par: i64,
    can_reuse: bool,
    group_par_is_source: bool,
}

fn select_register(avail: &[i32], gen: &mut Blake2Generator) -> i32 {
    if avail.is_empty() {
        return -1;
    }
    let index = if avail.len() > 1 { (gen.get_u32() as usize) % avail.len() } else { 0 };
    avail[index]
}

impl SsInstr {
    fn nop() -> SsInstr {
        SsInstr { info: &I_NOP, src: -1, dst: -1, mod_: 0, imm32: 0, op_group: INVALID, op_group_par: -1, can_reuse: false, group_par_is_source: false }
    }
    fn create_for_slot(&mut self, gen: &mut Blake2Generator, slot_size: i32, fetch_type: i32, is_last: bool) {
        match slot_size {
            3 => {
                let info = if is_last { SLOT_3L[(gen.get_byte() & 3) as usize] } else { SLOT_3[(gen.get_byte() & 1) as usize] };
                self.create(info, gen)
            }
            4 => {
                if fetch_type == 4 && !is_last {
                    self.create(&I_IMUL_R, gen)
                } else {
                    let info = SLOT_4[(gen.get_byte() & 1) as usize];
                    self.create(info, gen)
                }
            }
            7 => {
                let info = SLOT_7[(gen.get_byte() & 1) as usize];
                self.create(info, gen)
            }
            8 => {
                let info = SLOT_8[(gen.get_byte() & 1) as usize];
                self.create(info, gen)
            }
            9 => {
                let info = SLOT_9[(gen.get_byte() & 1) as usize];
                self.create(info, gen)
            }
            10 => self.create(&I_IMUL_RCP, gen),
            _ => panic!("bad slot"),
        }
    }
    fn create(&mut self, info: &'static InstrInfo, gen: &mut Blake2Generator) {
        self.info = info;
        self.src = -1;
        self.dst = -1;
        self.can_reuse = false;
        self.group_par_is_source = false;
        match info.ty {
            ISUB_R => { self.mod_ = 0; self.imm32 = 0; self.op_group = IADD_RS; self.group_par_is_source = true; }
            IXOR_R => { self.mod_ = 0; self.imm32 = 0; self.op_group = IXOR_R; self.group_par_is_source = true; }
            IADD_RS => { self.mod_ = gen.get_byte() as u32; self.imm32 = 0; self.op_group = IADD_RS; self.group_par_is_source = true; }
            IMUL_R => { self.mod_ = 0; self.imm32 = 0; self.op_group = IMUL_R; self.group_par_is_source = true; }
            IROR_C => {
                self.mod_ = 0;
                loop {
                    self.imm32 = (gen.get_byte() & 63) as u32;
                    if self.imm32 != 0 { break; }
                }
                self.op_group = IROR_C;
                self.op_group_par = -1;
            }
            IADD_C7 | IADD_C8 | IADD_C9 => { self.mod_ = 0; self.imm32 = gen.get_u32(); self.op_group = IADD_C7; self.op_group_par = -1; }
            IXOR_C7 | IXOR_C8 | IXOR_C9 => { self.mod_ = 0; self.imm32 = gen.get_u32(); self.op_group = IXOR_C7; self.op_group_par = -1; }
            IMULH_R => { self.can_reuse = true; self.mod_ = 0; self.imm32 = 0; self.op_group = IMULH_R; self.op_group_par = gen.get_u32() as i64; }
            ISMULH_R => { self.can_reuse = true; self.mod_ = 0; self.imm32 = 0; self.op_group = ISMULH_R; self.op_group_par = gen.get_u32() as i64; }
            IMUL_RCP => {
                self.mod_ = 0;
                loop {
                    self.imm32 = gen.get_u32();
                    if self.imm32 & self.imm32.wrapping_sub(1) != 0 { break; }
                }
                self.op_group = IMUL_RCP;
                self.op_group_par = -1;
            }
            _ => {}
        }
    }
    fn select_destination(&mut self, cycle: i32, allow_chained_mul: bool, regs: &[RegInfo; 8], gen: &mut Blake2Generator) -> bool {
        let mut avail = Vec::with_capacity(8);
        for i in 0..8i32 {
            let r = &regs[i as usize];
            if r.latency <= cycle
                && (self.can_reuse || i != self.src)
                && (allow_chained_mul || self.op_group != IMUL_R || r.last_op_group != IMUL_R)
                && (r.last_op_group != self.op_group || r.last_op_par != self.op_group_par)
                && (self.info.ty != IADD_RS || i != REG_NEEDS_DISPLACEMENT)
            {
                avail.push(i);
            }
        }
        self.dst = select_register(&avail, gen);
        self.dst >= 0
    }
    fn select_source(&mut self, cycle: i32, regs: &[RegInfo; 8], gen: &mut Blake2Generator) -> bool {
        let mut avail = Vec::with_capacity(8);
        for i in 0..8i32 {
            if regs[i as usize].latency <= cycle {
                avail.push(i);
            }
        }
        if avail.len() == 2 && self.info.ty == IADD_RS && (avail[0] == REG_NEEDS_DISPLACEMENT || avail[1] == REG_NEEDS_DISPLACEMENT) {
            self.src = REG_NEEDS_DISPLACEMENT;
            self.op_group_par = REG_NEEDS_DISPLACEMENT as i64;
            return true;
        }
        self.src = select_register(&avail, gen);
        if self.src >= 0 {
            if self.group_par_is_source {
                self.op_group_par = self.src as i64;
            }
            return true;
        }
        false
    }
}

const SS_LATENCY: i32 = 170;
const CYCLE_MAP_SIZE: usize = SS_LATENCY as usize + 4;
const LOOK_FORWARD_CYCLES: i32 = 4;
const MAX_THROWAWAY_COUNT: i32 = 256;
const SUPERSCALAR_MAX_SIZE: i32 = 3 * SS_LATENCY + 2;

fn schedule_uop(commit: bool, uop: u8, port_busy: &mut [u8], mut cycle: usize) -> i32 {
    while cycle < CYCLE_MAP_SIZE {
        if uop & P5 != 0 && port_busy[cycle * 3 + 2] == 0 {
            if commit { port_busy[cycle * 3 + 2] = uop; }
            return cycle as i32;
        }
        if uop & P0 != 0 && port_busy[cycle * 3] == 0 {
            if commit { port_busy[cycle * 3] = uop; }
            return cycle as i32;
        }
        if uop & P1 != 0 && port_busy[cycle * 3 + 1] == 0 {
            if commit { port_busy[cycle * 3 + 1] = uop; }
            return cycle as i32;
        }
        cycle += 1;
    }
    -1
}

fn schedule_mop(commit: bool, m: &MacroOp, port_busy: &mut [u8], mut cycle: i32, dep_cycle: i32) -> i32 {
    if m.dependent {
        cycle = cycle.max(dep_cycle);
    }
    if m.uop1 == 0 {
        return cycle; // eliminated
    }
    if m.uop2 == 0 {
        return schedule_uop(commit, m.uop1, port_busy, cycle as usize);
    }
    let mut c = cycle as usize;
    while c < CYCLE_MAP_SIZE {
        let c1 = schedule_uop(false, m.uop1, port_busy, c);
        let c2 = schedule_uop(false, m.uop2, port_busy, c);
        if c1 >= 0 && c1 == c2 {
            if commit {
                schedule_uop(true, m.uop1, port_busy, c1 as usize);
                schedule_uop(true, m.uop2, port_busy, c2 as usize);
            }
            return c1;
        }
        c += 1;
    }
    -1
}

fn is_mul(t: i32) -> bool {
    t == IMUL_R || t == IMULH_R || t == ISMULH_R || t == IMUL_RCP
}

#[derive(Clone, Copy, Debug)]
pub struct SsOp {
    pub opcode: i32,
    pub dst: u8,
    pub src: u8,
    pub mod_: u8,
    pub imm32: u32,
}

#[derive(Clone, Debug)]
pub struct SsProgram {
    pub instrs: Vec<SsOp>,
    pub address_reg: usize,
}

pub fn generate(gen: &mut Blake2Generator) -> SsProgram {
    let mut port_busy = vec![0u8; CYCLE_MAP_SIZE * 3];
    let mut regs = [RegInfo { latency: 0, last_op_group: INVALID, last_op_par: -1 }; 8];
    let mut prog: Vec<SsOp> = Vec::new();
    let mut cur = SsInstr::nop();
    let mut macro_op_index: i32 = 0;
    let mut cycle: i32 = 0;
    let mut dep_cycle: i32 = 0;
    let mut ports_saturated = false;
    let mut program_size: i32 = 0;
    let mut mul_count: i32 = 0;
    let mut throw_away_count: i32 = 0;
    let mut decode_cycle = 0;
    while decode_cycle < SS_LATENCY && !ports_saturated && program_size < SUPERSCALAR_MAX_SIZE {
        let buf = fetch_next(cur.info.ty, decode_cycle, mul_count, gen);
        let mut buffer_index = 0usize;
        while buffer_index < buf.counts.len() {
            let top_cycle = cycle;
            if macro_op_index >= cur.info.ops.len() as i32 {
                if ports_saturated || program_size >= SUPERSCALAR_MAX_SIZE {
                    break;
                }
                cur.create_for_slot(gen, buf.counts[buffer_index], buf.index, buf.counts.len() == buffer_index + 1);
                macro_op_index = 0;
            }
            let m = cur.info.ops[macro_op_index as usize];
            let mut schedule_cycle = schedule_mop(false, &m, &mut port_busy, cycle, dep_cycle);
            if schedule_cycle < 0 {
                ports_saturated = true;
                break;
            }
            if macro_op_index == cur.info.src_op {
                let mut forward = 0;
                while forward < LOOK_FORWARD_CYCLES && !cur.select_source(schedule_cycle, &regs, gen) {
                    schedule_cycle += 1;
                    cycle += 1;
                    forward += 1;
                }
                if forward == LOOK_FORWARD_CYCLES {
                    if throw_away_count < MAX_THROWAWAY_COUNT {
                        throw_away_count += 1;
                        macro_op_index = cur.info.ops.len() as i32;
                        continue;
                    }
                    cur = SsInstr::nop();
                    break;
                }
            }
            if macro_op_index == cur.info.dst_op {
                let mut forward = 0;
                while forward < LOOK_FORWARD_CYCLES && !cur.select_destination(schedule_cycle, throw_away_count > 0, &regs, gen) {
                    schedule_cycle += 1;
                    cycle += 1;
                    forward += 1;
                }
                if forward == LOOK_FORWARD_CYCLES {
                    if throw_away_count < MAX_THROWAWAY_COUNT {
                        throw_away_count += 1;
                        macro_op_index = cur.info.ops.len() as i32;
                        continue;
                    }
                    cur = SsInstr::nop();
                    break;
                }
            }
            throw_away_count = 0;
            schedule_cycle = schedule_mop(true, &m, &mut port_busy, schedule_cycle, schedule_cycle);
            if schedule_cycle < 0 {
                ports_saturated = true;
                break;
            }
            dep_cycle = schedule_cycle + m.latency;
            if macro_op_index == cur.info.result_op {
                let ri = &mut regs[cur.dst as usize];
                ri.latency = dep_cycle;
                ri.last_op_group = cur.op_group;
                ri.last_op_par = cur.op_group_par;
            }
            buffer_index += 1;
            macro_op_index += 1;
            if schedule_cycle >= SS_LATENCY {
                ports_saturated = true;
            }
            cycle = top_cycle;
            if macro_op_index >= cur.info.ops.len() as i32 {
                prog.push(SsOp {
                    opcode: cur.info.ty,
                    dst: cur.dst as u8,
                    src: if cur.src >= 0 { cur.src as u8 } else { cur.dst as u8 },
                    mod_: cur.mod_ as u8,
                    imm32: cur.imm32,
                });
                program_size += 1;
                if is_mul(cur.info.ty) {
                    mul_count += 1;
                }
            }
        }
        cycle += 1;
        decode_cycle += 1;
    }
    let mut asic = [0i32; 8];
    for ins in &prog {
        let lat_dst = asic[ins.dst as usize] + 1;
        let lat_src = if ins.dst != ins.src { asic[ins.src as usize] + 1 } else { 0 };
        asic[ins.dst as usize] = lat_dst.max(lat_src);
    }
    let mut asic_max = 0;
    let mut address_reg = 0;
    for i in 0..8 {
        if asic[i] > asic_max {
            asic_max = asic[i];
            address_reg = i;
        }
    }
    SsProgram { instrs: prog, address_reg }
}

/// The 8 programs for a seed key.
pub fn build_programs(key: &[u8]) -> Vec<SsProgram> {
    let mut gen = Blake2Generator::new(key, 0);
    (0..8).map(|_| generate(&mut gen)).collect()
}

/// randomx_reciprocal(divisor): floor(2^x / divisor) with the largest x such that the result fits 64 bits.
pub fn reciprocal(divisor: u32) -> u64 {
    let d = divisor as u128;
    let shift = 32 - divisor.leading_zeros();
    ((1u128 << (63 + shift)) / d) as u64
}

/// Reference execution of one program on a register file.
pub fn exec(prog: &SsProgram, r: &mut [u64; 8]) {
    for ins in &prog.instrs {
        let d = ins.dst as usize;
        let s = ins.src as usize;
        let imm = ins.imm32 as i32 as i64 as u64;
        match ins.opcode {
            ISUB_R => r[d] = r[d].wrapping_sub(r[s]),
            IXOR_R => r[d] ^= r[s],
            IADD_RS => r[d] = r[d].wrapping_add(r[s] << ((ins.mod_ >> 2) & 3)),
            IMUL_R => r[d] = r[d].wrapping_mul(r[s]),
            IROR_C => r[d] = r[d].rotate_right(ins.imm32 & 63),
            IADD_C7 | IADD_C8 | IADD_C9 => r[d] = r[d].wrapping_add(imm),
            IXOR_C7 | IXOR_C8 | IXOR_C9 => r[d] ^= imm,
            IMULH_R => r[d] = ((r[d] as u128 * r[s] as u128) >> 64) as u64,
            ISMULH_R => r[d] = ((r[d] as i64 as i128 * r[s] as i64 as i128) >> 64) as u64,
            IMUL_RCP => r[d] = r[d].wrapping_mul(reciprocal(ins.imm32)),
            _ => panic!("bad superscalar opcode"),
        }
    }
}

const SS_MUL: u64 = 6364136223846793005;
pub const SS_ADDS: [u64; 7] = [
    9298411001130361340, 12065312585734608966, 9306329213124626780, 5281919268842080866,
    10536153434571861004, 3398623926847679864, 9549104520008361294,
];
pub const CACHE_ITEMS: u64 = 4194304;

pub fn item_init(item: u64) -> [u64; 8] {
    let mut r = [0u64; 8];
    r[0] = (item.wrapping_add(1)).wrapping_mul(SS_MUL);
    for i in 0..7 {
        r[i + 1] = r[0] ^ SS_ADDS[i];
    }
    r
}

/// Reference dataset item (interpreted programs). `cache` is the 256 MiB cache as u64 words.
pub fn init_dataset_item_ref(cache: &[u64], progs: &[SsProgram], item: u64) -> [u64; 8] {
    let mut r = item_init(item);
    let mut rv = item;
    for p in progs {
        let mo = ((rv & (CACHE_ITEMS - 1)) as usize) * 8;
        exec(p, &mut r);
        for q in 0..8 {
            r[q] ^= cache[mo + q];
        }
        rv = r[p.address_reg];
    }
    r
}
