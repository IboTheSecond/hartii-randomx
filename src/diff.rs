//! Differential testing: x86-64 JIT (1-way + 2-way interleaved, all 4 Opts variants) vs pass-free reference interpreter
//! across thousands of random programs in all four IEEE-754 rounding modes.
use crate::aes::*;
use crate::blake2b::*;
use crate::mem::Region;
use crate::vectors::hex;
use crate::vm::*;
use std::io::Write;

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

/// Synthetic 2.18 GiB dataset: 64-bit word j is splitmix(j).
pub fn synthetic_dataset() -> Region {
    let r = Region::new(crate::dataset::DATASET_BYTES, false).unwrap();
    let words = crate::dataset::DATASET_BYTES / 8;
    let base = r.ptr() as usize;
    let n = std::thread::available_parallelism().map(|x| x.get()).unwrap_or(4);
    std::thread::scope(|s| {
        for t in 0..n {
            s.spawn(move || {
                let lo = words * t / n;
                let hi = words * (t + 1) / n;
                let p = base as *mut u64;
                for j in lo..hi {
                    unsafe { *p.add(j) = splitmix(j as u64) };
                }
            });
        }
    });
    r
}

fn case_input(s: usize, m: u32) -> Vec<u8> {
    format!("diff{}-{}", s, m).into_bytes()
}

/// Run one program on a fresh scratchpad; returns (hash of register file, hash of scratchpad, final fprc).
fn run_case(vm: &mut Vm, s: usize, m: u32, iters: u32) -> ([u8; 32], [u8; 32], u32) {
    let mut state = blake2b64(&case_input(s, m));
    let sp = vm.scratch_slice();
    fill_aes_1rx4(&mut state, sp);
    let mut prog = [0u8; PROGRAM_BYTES];
    fill_aes_4rx4(&state, &mut prog);
    vm.iterations = iters;
    vm.ctx.fprc = m;
    vm.run_program(&prog);
    let mut rf = [0u8; 256];
    vm.pack_regs(&mut rf);
    let fprc = vm.ctx.fprc;
    (blake2b32(&rf), blake2b32(vm.scratch_slice()), fprc)
}

pub fn cmd_diff(args: &[String]) -> i32 {
    let get = |k: &str, d: usize| -> usize {
        args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(d)
    };
    let cases = get("--cases", 2000);
    let dump_cases = get("--dump-cases", 0);
    let iters = get("--iters", 24).max(1) as u32;
    let out = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)).cloned();
    let ds = synthetic_dataset();
    let mut vi = Vm::new(Engine::Interp, Some(ds.ptr()), None, true).unwrap();
    let mut vjs: Vec<Vm> = Vec::new();
    for (sm, ms, pf) in [(true, true, 1u8), (false, false, 0), (true, false, 2), (false, true, 3)] {
        vjs.push(Vm::with_opts(Engine::Jit, Some(ds.ptr()), None, true, crate::jit::Opts { swap_movs: sm, mxcsr_skip: ms, prefetch: pf }, false).unwrap());
    }
    let mut bad = 0;
    let mut dump = String::new();
    let mut modes_seen = [0u32; 4];
    for s in 0..cases {
        for m in 0..4u32 {
            let a = run_case(&mut vi, s, m, iters);
            modes_seen[a.2 as usize] += 1;
            for (vi_idx, vj) in vjs.iter_mut().enumerate() {
              let b = run_case(vj, s, m, iters);
              if a != b {
                bad += 1;
                if bad < 10 {
                    println!("variant {} MISMATCH case {} mode {}: interp {} {} fprc {} / jit {} {} fprc {}", vi_idx, s, m, hex(&a.0[..8]), hex(&a.1[..8]), a.2, hex(&b.0[..8]), hex(&b.1[..8]), b.2);
                }
              }
            }
            if s < dump_cases {
                dump.push_str(&format!("{} {} {} {} {}\n", s, m, hex(&a.0), hex(&a.1), a.2));
            }
        }
    }
    // Also cross-check Vm2 (interleaved 2-way JIT) against pass-free reference interpreter
    let pair_count = (cases / 10).clamp(1, 50);
    let mut vi_full = Vm::new(Engine::Interp, Some(ds.ptr()), None, true).unwrap();
    vi_full.iterations = iters;
    let mut v2 = Vm2::new(ds.ptr(), true, crate::jit::Opts::default(), false).unwrap();
    v2.iterations = iters;
    for p in 0..pair_count {
        let i0 = case_input(p * 2, 0);
        let i1 = case_input(p * 2 + 1, 1);
        let got = v2.hash2([&i0, &i1]);
        if got[0] != vi_full.hash(&i0) || got[1] != vi_full.hash(&i1) {
            bad += 1;
            if bad < 10 {
                println!("Vm2 interleaved MISMATCH pair {}", p);
            }
        }
    }
    println!("interp (raw) vs jit (1-way + {} Vm2 pairs): {} programs x 4 rounding modes x {} iterations, {} mismatches (final fprc histogram {:?})", pair_count, cases, iters, bad, modes_seen);
    if let Some(p) = out {
        std::fs::File::create(&p).unwrap().write_all(dump.as_bytes()).unwrap();
        println!("wrote {} reference lines to {}", dump_cases * 4, p);
    }
    if bad == 0 { 0 } else { 1 }
}
