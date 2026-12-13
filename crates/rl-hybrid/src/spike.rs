//! P2-01 experiments with native replacement hooks on the guest CPU (tests only). The
//! mechanism they settled lives in `crate::native`; the RNG replacement is now the `#[port]`
//! `rl_game::rng::rand_with_flags`, installed through the registry.

pub use crate::machine::{Uc, rd_bytes, rd32, reg, set_reg, wr32};
pub use crate::native::{MAX_NESTED, NESTED_RET, NestedError, add_native_hook, call_guest};
use unicorn_engine::RegisterX86;

/// Guest address of the Park-Miller RNG and of its seed.
pub const RNG: u32 = 0x4704dc;
pub const SEED: u32 = rl_game::rng::SEED;
/// First bytes of the original RNG (`push ebx; push ecx; push edx; mov ebx, 0x1f31d`).
pub const RNG_ORIG: [u8; 8] = [0x53, 0x51, 0x52, 0xbb, 0x1d, 0xf3, 0x01, 0x00];

/// Installs the RNG port alone, through the registry (`RL_NATIVE=0x4704dc`). Returns `false`
/// (and changes nothing) if `0x4704dc` does not hold the original code.
pub fn install_rng(uc: &mut Uc<'_>) -> Result<bool, String> {
    let sel = rl_game::port::Selection::parse("0x4704dc")?;
    Ok(crate::native::install(uc, &sel, false)?.installed == [RNG])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::testing::{machine, run_to_exit};
    use crate::machine::{Action, Machine, wr_bytes};
    use crate::pe::testing::slot;
    use std::time::Instant;

    const CALLER: u32 = 0x401000;
    const LEAF: u32 = 0x401100;
    const INNER: u32 = 0x401200;
    const IMPORTER: u32 = 0x401300;
    const SENTINEL: u32 = 0x4014f0;
    const COUNTER: u32 = 0x403004;
    const RESULT: u32 = 0x403000;
    const MISSED: u32 = 0x40300c;

    fn push(v: u32) -> Vec<u8> {
        let mut c = vec![0x68];
        c.extend_from_slice(&v.to_le_bytes());
        c
    }

    fn call(at: u32, target: u32) -> Vec<u8> {
        let mut c = vec![0xe8];
        c.extend_from_slice(&target.wrapping_sub(at + 5).to_le_bytes());
        c
    }

    fn call_slot(i: usize) -> Vec<u8> {
        let mut c = vec![0xff, 0x15];
        c.extend_from_slice(&slot(i).to_le_bytes());
        c
    }

    fn exit(slot: usize) -> Vec<u8> {
        [push(0), call_slot(slot), vec![0xc3]].concat()
    }

    fn at(code: &mut Vec<u8>, addr: u32, bytes: &[u8]) {
        let off = (addr - 0x401000) as usize;
        if code.len() < off + bytes.len() {
            code.resize(off + bytes.len(), 0x90);
        }
        code[off..off + bytes.len()].copy_from_slice(bytes);
    }

    /// Writes guest code and drops the cached translation of that range. Unicorn
    /// does not invalidate translated blocks on `mem_write` by itself.
    fn patch(uc: &mut Uc<'_>, addr: u32, bytes: &[u8]) {
        wr_bytes(uc, addr, bytes);
        uc.ctl_remove_cache(addr.into(), (addr + bytes.len() as u32).into()).unwrap();
    }

    /// The caller calls `LEAF`, stores EAX, and exits. `LEAF` increments `COUNTER`.
    fn leaf_machine() -> Machine {
        let mut code = call(CALLER, LEAF);
        code.extend([0xa3, 0x00, 0x30, 0x40, 0x00]); // mov [RESULT], eax
        code.extend(exit(0));
        at(&mut code, LEAF, &[0xa1, 0x04, 0x30, 0x40, 0x00, 0x40, 0xa3, 0x04, 0x30, 0x40, 0x00, 0xc3]);
        let mut m = machine(&code, &["ExitProcess"]);
        assert_eq!(run_to_exit(&mut m), Ok(0));
        assert_eq!(rd32(&m.uc, RESULT), 1);
        assert_eq!(rd32(&m.uc, COUNTER), 1);
        m
    }

    /// Adding a hook after a block was translated leaves the old translation in
    /// place, which is why the experiments below flush the cache before rerunning.
    fn retrigger(uc: &mut Uc<'_>, addr: u32) {
        uc.ctl_remove_cache(addr.into(), (addr + 1).into()).unwrap();
    }

    #[test]
    fn hook_with_set_pc_and_stop() {
        let mut m = leaf_machine();
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, |uc, _, _| {
            let ret = rd32(uc, reg(uc, RegisterX86::ESP));
            set_reg(uc, RegisterX86::EAX, 99);
            set_reg(uc, RegisterX86::ESP, reg(uc, RegisterX86::ESP) + 4);
            assert_eq!(uc.set_pc(ret as u64), Ok(()));
            assert_eq!(uc.emu_stop(), Ok(()));
        })
        .unwrap();
        retrigger(&mut m.uc, LEAF);
        m.uc.emu_start(CALLER.into(), 0, 0, 0).unwrap();
        // `emu_stop` stops after the hook: the new PC is visible, but the caller
        // has not stored EAX yet. A restart at that PC completes the call.
        assert_eq!(reg(&m.uc, RegisterX86::EIP), CALLER + 5);
        assert_eq!(reg(&m.uc, RegisterX86::EAX), 99);
        wr32(&mut m.uc, RESULT, 0);
        m.uc.emu_start(reg(&m.uc, RegisterX86::EIP).into(), 0, 0, 0).unwrap();
        assert_eq!(rd32(&m.uc, RESULT), 99);
        assert_eq!(rd32(&m.uc, COUNTER), 1); // from the baseline run only
    }

    #[test]
    fn hook_with_set_pc_only() {
        let mut m = leaf_machine();
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, |uc, _, _| {
            let ret = rd32(uc, reg(uc, RegisterX86::ESP));
            set_reg(uc, RegisterX86::EAX, 99);
            set_reg(uc, RegisterX86::ESP, reg(uc, RegisterX86::ESP) + 4);
            assert_eq!(uc.set_pc(ret as u64), Ok(()));
        })
        .unwrap();
        retrigger(&mut m.uc, LEAF);
        wr32(&mut m.uc, RESULT, 0);
        wr32(&mut m.uc, COUNTER, 0);
        assert_eq!(run_to_exit(&mut m), Ok(0));
        assert_eq!(rd32(&m.uc, RESULT), 99);
        assert_eq!(rd32(&m.uc, COUNTER), 0);
    }

    #[test]
    fn hook_plus_patch_to_ret() {
        let mut m = leaf_machine();
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, |uc, _, _| {
            set_reg(uc, RegisterX86::EAX, 99);
        })
        .unwrap();
        // The hook fires before the instruction at LEAF; a `ret` there skips the
        // original body without any control manipulation from inside the hook.
        patch(&mut m.uc, LEAF, &[0xc3]);
        wr32(&mut m.uc, RESULT, 0);
        wr32(&mut m.uc, COUNTER, 0);
        assert_eq!(run_to_exit(&mut m), Ok(0));
        eprintln!("patched: result={} counter={}", rd32(&m.uc, RESULT), rd32(&m.uc, COUNTER));
        assert_eq!(rd32(&m.uc, RESULT), 99);
        assert_eq!(rd32(&m.uc, COUNTER), 0);
    }

    #[test]
    fn hook_plus_patch_to_ret_n() {
        let mut code = push(11);
        code.extend(push(22));
        code.extend(call(CALLER + code.len() as u32, LEAF));
        code.extend([0x81, 0xc4, 0x08, 0x00, 0x00, 0x00]); // add esp, 8
        code.extend([0xa3, 0x00, 0x30, 0x40, 0x00]);
        code.extend(exit(0));
        at(&mut code, LEAF, &[0xa1, 0x04, 0x30, 0x40, 0x00, 0x40, 0xa3, 0x04, 0x30, 0x40, 0x00, 0xc2, 0x08, 0x00]);
        let mut m = machine(&code, &["ExitProcess"]);
        let esp_before = reg(&m.uc, RegisterX86::ESP);
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, |uc, _, _| {
            let esp = reg(uc, RegisterX86::ESP);
            set_reg(uc, RegisterX86::EAX, rd32(uc, esp + 4) + rd32(uc, esp + 8));
            eprintln!("args: {} {}, esp={:#x}", rd32(uc, esp + 4), rd32(uc, esp + 8), esp);
        })
        .unwrap();
        patch(&mut m.uc, LEAF, &[0xc2, 0x08, 0x00]);
        assert_eq!(run_to_exit(&mut m), Ok(0));
        eprintln!(
            "ret8: result={} counter={} esp={:#x}",
            rd32(&m.uc, RESULT),
            rd32(&m.uc, COUNTER),
            reg(&m.uc, RegisterX86::ESP)
        );
        assert_eq!(rd32(&m.uc, RESULT), 33);
        assert_eq!(rd32(&m.uc, COUNTER), 0);
        assert_eq!(reg(&m.uc, RegisterX86::ESP), esp_before);
    }

    #[test]
    fn nested_guest_calls_and_imports() {
        let mut code = call(CALLER, LEAF);
        code.extend([0xa3, 0x00, 0x30, 0x40, 0x00]);
        code.extend(exit(1));
        at(&mut code, LEAF, &[0xa1, 0x04, 0x30, 0x40, 0x00, 0x40, 0xa3, 0x04, 0x30, 0x40, 0x00, 0xc3]);
        at(&mut code, INNER, &[0xa1, 0x04, 0x30, 0x40, 0x00, 0x40, 0xa3, 0x04, 0x30, 0x40, 0x00, 0xc3]);
        at(&mut code, IMPORTER, &[0xff, 0x15]);
        at(&mut code, IMPORTER + 2, &slot(0).to_le_bytes());
        at(&mut code, IMPORTER + 6, &[0xc3]);
        at(&mut code, SENTINEL, &[0xf4]); // hlt: reached only if the ret address is wrong
        let mut m = machine(&code, &["GetVersion", "ExitProcess"]);
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, |uc: &mut Uc<'_>, _, _| {
            let esp = reg(uc, RegisterX86::ESP);
            wr32(uc, 0x403008, rd32(uc, esp)); // outer return address
            // Call a plain guest leaf, with a sentinel return address below the
            // outer call frame (which must stay intact for the outer `ret`).
            set_reg(uc, RegisterX86::ESP, esp - 4);
            wr32(uc, esp - 4, SENTINEL);
            let r = uc.emu_start(INNER.into(), SENTINEL.into(), 0, 0);
            let inner = reg(uc, RegisterX86::EAX);
            eprintln!("nested inner: {r:?} eax={inner:#x} eip={:#x}", reg(uc, RegisterX86::EIP));
            wr32(uc, 0x40300c, r.is_ok() as u32);
            // Call a guest function that reaches an import stub.
            set_reg(uc, RegisterX86::ESP, esp - 4);
            wr32(uc, esp - 4, SENTINEL);
            let r = uc.emu_start(IMPORTER.into(), SENTINEL.into(), 0, 0);
            eprintln!(
                "nested import: {r:?} eax={:#x} eip={:#x} pending={}",
                reg(uc, RegisterX86::EAX),
                reg(uc, RegisterX86::EIP),
                uc.get_data().pending.is_some()
            );
            wr32(uc, 0x403010, reg(uc, RegisterX86::EAX));
            wr32(uc, 0x403014, r.is_ok() as u32);
            // Restore the outer frame: the patched `ret` at LEAF pops its address.
            set_reg(uc, RegisterX86::ESP, esp);
            set_reg(uc, RegisterX86::EAX, inner);
        })
        .unwrap();
        patch(&mut m.uc, LEAF, &[0xc3]);
        let run = run_to_exit(&mut m);
        eprintln!(
            "outer: {run:?} eip={:#x} pending={} result={} counter={}",
            reg(&m.uc, RegisterX86::EIP),
            m.uc.get_data().pending.is_some(),
            rd32(&m.uc, RESULT),
            rd32(&m.uc, COUNTER)
        );
        assert_eq!(run, Ok(0));
        assert_eq!(rd32(&m.uc, 0x403008), CALLER + 5);
        assert_eq!(rd32(&m.uc, 0x40300c), 1);
        assert_eq!(rd32(&m.uc, 0x403010), 0xc000_0a04);
        assert_eq!(rd32(&m.uc, 0x403014), 1);
        assert_eq!(rd32(&m.uc, RESULT), 1);
        assert_eq!(rd32(&m.uc, COUNTER), 1);
        assert_eq!(m.uc.get_data().api_counts["GetVersion"], 1);
    }

    #[test]
    fn nested_call_can_hit_another_native_hook() {
        let mut code = call(CALLER, LEAF);
        code.extend([0xa3, 0x00, 0x30, 0x40, 0x00]);
        code.extend(exit(0));
        at(&mut code, LEAF, &[0xc3]);
        at(&mut code, INNER, &[0xb8, 0x37, 0x00, 0x00, 0x00, 0xc3]); // mov eax, 0x37; ret
        let mut m = machine(&code, &["ExitProcess"]);
        m.uc.add_code_hook(INNER as u64, INNER as u64, |uc, _, _| {
            set_reg(uc, RegisterX86::EAX, 0x55);
        })
        .unwrap();
        patch(&mut m.uc, INNER, &[0xc3]);
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, |uc: &mut Uc<'_>, _, _| {
            let esp = reg(uc, RegisterX86::ESP);
            set_reg(uc, RegisterX86::ESP, esp - 4);
            wr32(uc, esp - 4, SENTINEL);
            let r = uc.emu_start(INNER.into(), SENTINEL.into(), 0, 0);
            eprintln!("nested native: {r:?} eax={:#x} eip={:#x}", reg(uc, RegisterX86::EAX), reg(uc, RegisterX86::EIP));
            wr32(uc, RESULT, reg(uc, RegisterX86::EAX));
            wr32(uc, 0x403008, r.is_ok() as u32);
            set_reg(uc, RegisterX86::ESP, esp);
        })
        .unwrap();
        let run = run_to_exit(&mut m);
        eprintln!(
            "outer native: {run:?} eip={:#x} pending={}",
            reg(&m.uc, RegisterX86::EIP),
            m.uc.get_data().pending.is_some()
        );
        assert_eq!(run, Ok(0));
        assert_eq!(rd32(&m.uc, 0x403008), 1);
        assert_eq!(rd32(&m.uc, RESULT), 0x55); // the nested hook's EAX survives into the outer caller
    }

    #[test]
    fn costs_debug() {
        let n = 20_000u32;
        let mut code = vec![0xba];
        code.extend_from_slice(&n.to_le_bytes()); // mov edx, n
        let call_at = CALLER + code.len() as u32;
        code.extend(call(call_at, LEAF));
        let after = call_at + 5;
        code.extend([0x4a]); // dec edx
        code.extend([0x75, (call_at as i64 - (after as i64 + 3)) as i8 as u8]); // jnz call
        code.extend(exit(0));
        at(&mut code, LEAF, &[0x40, 0xc3]); // inc eax; ret
        let mut m = machine(&code, &["ExitProcess"]);
        let t = Instant::now();
        assert_eq!(run_to_exit(&mut m), Ok(0));
        let native_ns = t.elapsed().as_nanos() as f64 / n as f64;
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, |uc, _, _| set_reg(uc, RegisterX86::EAX, 7)).unwrap();
        patch(&mut m.uc, LEAF, &[0xc3]);
        wr32(&mut m.uc, COUNTER, 0);
        let t = Instant::now();
        assert_eq!(run_to_exit(&mut m), Ok(0));
        let hooked_ns = t.elapsed().as_nanos() as f64 / n as f64;
        eprintln!("debug: original {native_ns:.0} ns/call, hook+ret {hooked_ns:.0} ns/call");
    }

    #[test]
    fn costs_set_pc() {
        let n = 20_000u32;
        let mut code = vec![0xba];
        code.extend_from_slice(&n.to_le_bytes());
        let call_at = CALLER + code.len() as u32;
        code.extend(call(call_at, LEAF));
        let after = call_at + 5;
        code.extend([0x4a]);
        code.extend([0x75, (call_at as i64 - (after as i64 + 3)) as i8 as u8]);
        code.extend(exit(0));
        at(&mut code, LEAF, &[0x40, 0xc3]);
        let mut m = machine(&code, &["ExitProcess"]);
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, |uc, _, _| {
            let ret = rd32(uc, reg(uc, RegisterX86::ESP));
            set_reg(uc, RegisterX86::EAX, 7);
            set_reg(uc, RegisterX86::ESP, reg(uc, RegisterX86::ESP) + 4);
            assert_eq!(uc.set_pc(ret as u64), Ok(()));
        })
        .unwrap();
        retrigger(&mut m.uc, LEAF);
        let t = Instant::now();
        assert_eq!(run_to_exit(&mut m), Ok(0));
        let ns = t.elapsed().as_nanos() as f64 / n as f64;
        eprintln!("hook+set_pc: {ns:.0} ns/call");
        assert_eq!(rd32(&m.uc, COUNTER), 0);
    }

    #[test]
    #[ignore = "stress test; run in release"]
    fn nested_million() {
        // 10^6 native -> guest -> import chains, with a native hook at the entry.
        let n = 1_000_000u32;
        let mut code = vec![0xba];
        code.extend_from_slice(&n.to_le_bytes());
        let call_at = CALLER + code.len() as u32;
        code.extend(call(call_at, LEAF));
        let after = call_at + 5;
        code.extend([0x4a]);
        code.extend([0x75, (call_at as i64 - (after as i64 + 3)) as i8 as u8]);
        code.extend(exit(1));
        at(&mut code, LEAF, &[0xc3]);
        // INNER calls an import and returns to the sentinel supplied by the hook.
        at(&mut code, INNER, &[0xff, 0x15]);
        at(&mut code, INNER + 2, &slot(0).to_le_bytes());
        at(&mut code, INNER + 6, &[0xc3]);
        at(&mut code, SENTINEL, &[0xf4]);
        let mut m = machine(&code, &["GetVersion", "ExitProcess"]);
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, |uc: &mut Uc<'_>, _, _| {
            let esp = reg(uc, RegisterX86::ESP);
            set_reg(uc, RegisterX86::ESP, esp - 4);
            wr32(uc, esp - 4, SENTINEL);
            let r = uc.emu_start(INNER.into(), SENTINEL.into(), 0, 0);
            if r.is_err() {
                wr32(uc, 0x403008, rd32(uc, 0x403008) + 1);
            }
            set_reg(uc, RegisterX86::ESP, esp);
        })
        .unwrap();
        let t = Instant::now();
        let mut code_result = None;
        for _ in 0..20 {
            match m.step(60_000_000) {
                Ok(Some(c)) => {
                    code_result = Some(c);
                    break;
                }
                Ok(None) => {}
                Err(e) => panic!("{e}"),
            }
        }
        let ns = t.elapsed().as_nanos() as f64 / n as f64;
        eprintln!("nested chain (native -> guest -> import): {ns:.0} ns/call");
        assert_eq!(code_result, Some(0));
        assert_eq!(rd32(&m.uc, 0x403008), 0);
        assert_eq!(m.uc.get_data().api_counts["GetVersion"], n as u64);
    }

    #[test]
    fn rng_step_matches_the_original_sequence() {
        let mut seed = 1;
        let want = [0x41a7, 0x10d63af1, 0x60b7acd9, 0x3ab50c2a, 0x4431b782];
        let got: Vec<u32> = (0..5).map(|_| rl_game::rng::step(&mut seed)).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn installed_rng_hook_advances_the_seed_and_flags() {
        let mut uc = crate::machine::testing::bare_uc();
        wr_bytes(&mut uc, RNG, &RNG_ORIG);
        assert_eq!(install_rng(&mut uc), Ok(true));
        for (seed, want, flags) in [(1, 0x41a7, 0x2), (0x1f31d, 0x7ffff4eb, 0x17)] {
            wr32(&mut uc, SEED, seed);
            set_reg(&mut uc, RegisterX86::EDX, 0x2222);
            set_reg(&mut uc, RegisterX86::EFLAGS, 0x2);
            let esp = reg(&uc, RegisterX86::ESP);
            set_reg(&mut uc, RegisterX86::ESP, esp - 4);
            wr32(&mut uc, esp - 4, 0x401000);
            crate::native::emu_run(&mut uc, RNG, 0x401000).unwrap();
            assert_eq!(reg(&uc, RegisterX86::EIP), 0x401000);
            assert_eq!(reg(&uc, RegisterX86::ESP), esp, "the hook pops the return address");
            assert_eq!(rd32(&uc, SEED), want);
            assert_eq!(reg(&uc, RegisterX86::EAX), want);
            assert_eq!(reg(&uc, RegisterX86::EDX), 0x2222);
            assert_eq!(reg(&uc, RegisterX86::EFLAGS), flags);
        }
    }

    #[test]
    fn install_rng_leaves_unknown_code_alone() {
        let mut uc = crate::machine::testing::bare_uc();
        wr_bytes(&mut uc, RNG, &[0xc3]);
        assert_eq!(install_rng(&mut uc), Ok(false));
        assert_eq!(rd_bytes(&uc, RNG, 1), [0xc3]);
    }

    /// A guest loop that calls `RNG` `n` times and exits. Only the signature of the original is
    /// present; after it, a stand-in that undoes the pushes, counts the call at `MISSED` and
    /// returns without touching the seed. It runs only when Unicorn skips the hook.
    fn rng_loop(n: u32) -> Machine {
        let mut code = vec![0xb9];
        code.extend_from_slice(&n.to_le_bytes()); // mov ecx, n
        let call_at = CALLER + code.len() as u32;
        code.extend(call(call_at, RNG));
        code.extend([0x49, 0x75, (call_at as i64 - (call_at as i64 + 8)) as i8 as u8]); // dec ecx; jnz
        code.extend(exit(0));
        let mut m = machine(&code, &["ExitProcess"]);
        let mut sig = RNG_ORIG.to_vec();
        sig.extend([0x5a, 0x59, 0x5b, 0xff, 0x05]); // pop edx; pop ecx; pop ebx; inc dword [MISSED]
        sig.extend(MISSED.to_le_bytes());
        sig.push(0xc3);
        wr_bytes(&mut m.uc, RNG, &sig);
        wr32(&mut m.uc, SEED, 1);
        m
    }

    fn rng_after(n: u32) -> u32 {
        let mut seed = 1;
        for _ in 0..n {
            rl_game::rng::step(&mut seed);
        }
        seed
    }

    fn run_slices(m: &mut Machine, slice_us: u64) -> (u32, u32) {
        let mut slices = 0;
        loop {
            slices += 1;
            if let Some(c) = m.step(slice_us).unwrap() {
                return (c, slices);
            }
        }
    }

    /// Regression (review of PR #4): under `step(50)` the patched-`ret` version ran the hook
    /// twice per call now and then. Time slices are now refused once a native hook is in, and
    /// the hook completes the call itself.
    #[test]
    fn rng_hook_runs_once_per_call() {
        let n = 200_000;
        let mut m = rng_loop(n);
        assert_eq!(install_rng(&mut m.uc), Ok(true));
        let e = m.step(50).unwrap_err().to_string();
        assert!(e.contains("time slice"), "{e}");
        assert_eq!(m.step(0).unwrap(), Some(0));
        assert_eq!((rd32(&m.uc, SEED), rd32(&m.uc, MISSED)), (rng_after(n), 0));
    }

    /// Why time slices are refused with native hooks: how often each design's hook runs under
    /// `step(50)`. Timing-dependent, so only reported.
    #[test]
    #[ignore = "measurement; run in release"]
    fn patched_ret_hook_reruns_under_short_slices() {
        let n = 3_000_000;
        let mut m = rng_loop(n);
        m.uc.add_code_hook(RNG as u64, RNG as u64, |uc, _, _| {
            let mut seed = rd32(uc, SEED);
            set_reg(uc, RegisterX86::EAX, rl_game::rng::step(&mut seed));
            wr32(uc, SEED, seed);
            wr32(uc, COUNTER, rd32(uc, COUNTER) + 1);
        })
        .unwrap();
        patch(&mut m.uc, RNG, &[0xc3]);
        let (_, slices) = run_slices(&mut m, 50);
        eprintln!("patched ret, step(50), {slices} slices: {n} calls ran the hook {} times", rd32(&m.uc, COUNTER));
    }

    /// As above for the `set_pc` hook of `install_rng`: it never runs twice, but after some stop
    /// Unicorn skips nearly every later hook in the slice, and some runs never finish.
    #[test]
    #[ignore = "measurement; may hang; run in release"]
    fn set_pc_hook_under_short_slices() {
        let n = 3_000_000;
        let mut m = rng_loop(n);
        assert_eq!(install_rng(&mut m.uc), Ok(true));
        m.uc.get_data_mut().native_hooks = false; // bypass the guard
        let (_, slices) = run_slices(&mut m, 50);
        let missed = rd32(&m.uc, MISSED);
        assert_eq!(rd32(&m.uc, SEED), rng_after(n - missed), "never twice");
        eprintln!("install_rng, step(50), {slices} slices: {n} calls, hook skipped {missed} times");
    }

    /// The real executable (`RL_INSTALL`), if present, loaded into a bare guest.
    fn real_exe() -> Option<impl Fn() -> Uc<'static>> {
        let Some(dir) = std::env::var_os("RL_INSTALL") else {
            eprintln!("skipped: RL_INSTALL not set");
            return None;
        };
        let Ok(bytes) = std::fs::read(std::path::Path::new(&dir).join("RISING.EXE")) else {
            eprintln!("skipped: no RISING.EXE in RL_INSTALL");
            return None;
        };
        let img = crate::pe::load(&bytes).unwrap();
        Some(move || {
            let mut uc = crate::machine::testing::bare_uc();
            for (a, d) in &img.chunks {
                if *a < 0x60_0000 {
                    wr_bytes(&mut uc, *a, &d[..d.len().min((0x60_0000 - a) as usize)]);
                }
            }
            uc
        })
    }

    /// Cost of the real RNG against its replacement: a guest loop of `call 0x4704dc`.
    #[test]
    #[ignore = "measurement; needs RL_INSTALL; run in release"]
    fn rng_costs_on_the_real_exe() {
        let Some(load) = real_exe() else { return };
        const LOOP: u32 = 0x0f00_0000; // bottom of the stack mapping, far below ESP
        let n = 1_000_000u32;
        let mut code = vec![0xb9];
        code.extend_from_slice(&n.to_le_bytes());
        let call_at = LOOP + code.len() as u32;
        code.extend(call(call_at, RNG));
        code.extend([0x49, 0x75, (call_at as i64 - (call_at as i64 + 8)) as i8 as u8, 0xf4]);
        for native in [false, true] {
            let mut uc = load();
            if native {
                assert_eq!(install_rng(&mut uc), Ok(true));
            }
            wr_bytes(&mut uc, LOOP, &code);
            wr32(&mut uc, SEED, 1);
            let t = Instant::now();
            uc.emu_start(LOOP.into(), (LOOP + code.len() as u32).into(), 0, 0).unwrap();
            let ns = t.elapsed().as_nanos() as f64 / n as f64;
            assert_eq!(rd32(&uc, SEED), rng_after(n));
            eprintln!("real RNG, {}: {ns:.0} ns/call", if native { "native hook (set_pc)" } else { "original" });
        }
    }

    /// Guest vs native for the real `0x4704dc`, when the game is installed (`RL_INSTALL`).
    #[test]
    fn rng_hook_matches_the_guest_function() {
        let Some(load) = real_exe() else { return };
        let (mut guest, mut native) = (load(), load());
        assert_eq!(install_rng(&mut native), Ok(true));
        let regs = [
            RegisterX86::EAX,
            RegisterX86::EBX,
            RegisterX86::ECX,
            RegisterX86::EDX,
            RegisterX86::ESI,
            RegisterX86::EDI,
            RegisterX86::EBP,
            RegisterX86::ESP,
            RegisterX86::EIP,
        ];
        let run = |uc: &mut Uc<'_>, seed: u32, flags: u32| {
            wr32(uc, SEED, seed);
            for (i, r) in regs[..7].iter().enumerate() {
                set_reg(uc, *r, 0x1111_1111 * (i as u32 + 1));
            }
            set_reg(uc, RegisterX86::EFLAGS, flags);
            set_reg(uc, RegisterX86::ESP, 0x0f0f_f000);
            wr32(uc, 0x0f0f_f000, CALLER);
            crate::native::emu_run(uc, RNG, CALLER).unwrap();
            let mut out: Vec<u32> = regs.iter().map(|r| reg(uc, *r)).collect();
            out.push(reg(uc, RegisterX86::EFLAGS) & 0x8d5);
            out.push(rd32(uc, SEED));
            out
        };
        let seeds = [
            0,
            1,
            2,
            0x41a7,
            0x1f31c,
            0x1f31d,
            0x1f31e,
            0x7fff_fffe,
            0x7fff_ffff,
            0x8000_0000,
            0xdead_beef,
            0xffff_ffff,
        ];
        for seed in seeds {
            for flags in [0x2, 0x8d7] {
                assert_eq!(
                    run(&mut guest, seed, flags),
                    run(&mut native, seed, flags),
                    "seed {seed:#x} flags {flags:#x}"
                );
            }
        }
        let mut seed = 1;
        for _ in 0..10_000 {
            let g = run(&mut guest, seed, 0x2);
            assert_eq!(g, run(&mut native, seed, 0x2));
            seed = g[10];
        }
    }

    // ---- nested calls through `call_guest` ----

    /// The caller calls `LEAF` (a native hook running `body`), stores EAX and exits through the
    /// last import. `INNER` holds `inner`.
    fn nested_machine(inner: &[u8], imports: &[&str], mut body: impl FnMut(&mut Uc<'_>) + 'static) -> Machine {
        let mut code = call(CALLER, LEAF);
        code.extend([0xa3, 0x00, 0x30, 0x40, 0x00]);
        code.extend(exit(imports.len() - 1));
        at(&mut code, LEAF, &[0xc3]);
        at(&mut code, INNER, inner);
        let mut m = machine(&code, imports);
        m.uc.add_code_hook(LEAF as u64, LEAF as u64, move |uc: &mut Uc<'_>, _, _| body(uc)).unwrap();
        m
    }

    /// A bare nested `emu_start` with the sentinel pushed below the outer frame.
    fn bare_nested(uc: &mut Uc<'_>) -> (u32, u32, bool) {
        let esp = reg(uc, RegisterX86::ESP);
        wr32(uc, esp - 4, NESTED_RET);
        set_reg(uc, RegisterX86::ESP, esp - 4);
        let r = uc.emu_start(INNER.into(), NESTED_RET.into(), 0, 0);
        let out = (reg(uc, RegisterX86::EIP), reg(uc, RegisterX86::EAX), r.is_ok());
        set_reg(uc, RegisterX86::ESP, esp);
        out
    }

    #[test]
    fn call_guest_returns_eax_and_restores_esp() {
        // mov eax, [esp+4]; add eax, [esp+8]; ret 8
        let inner = [0x8b, 0x44, 0x24, 0x04, 0x03, 0x44, 0x24, 0x08, 0xc2, 0x08, 0x00];
        let mut m = nested_machine(&inner, &["ExitProcess"], |uc| {
            let esp = reg(uc, RegisterX86::ESP);
            let r = call_guest(uc, INNER, &[40, 2]);
            wr32(uc, COUNTER, (reg(uc, RegisterX86::ESP) == esp) as u32);
            set_reg(uc, RegisterX86::EAX, r.unwrap());
        });
        assert_eq!(run_to_exit(&mut m), Ok(0));
        assert_eq!(rd32(&m.uc, RESULT), 42);
        assert_eq!(rd32(&m.uc, COUNTER), 1);
    }

    #[test]
    fn call_guest_reports_a_fault() {
        let mut m = nested_machine(&[0xa1, 0, 0, 0, 0x90, 0xc3], &["ExitProcess"], |uc| {
            let r = call_guest(uc, INNER, &[]);
            assert!(matches!(r, Err(NestedError::Fault { eip: INNER, .. })), "{r:?}");
            let _ = uc.emu_stop();
        });
        let _ = m.step(1_000_000);
    }

    /// A nested callee that reaches a yielding import does not finish: a bare `emu_start`
    /// returns Ok with EIP at the stub and the driver's action pending. `call_guest` says so.
    #[test]
    fn nested_call_to_a_yielding_import_is_reported() {
        for (name, args) in [("PeekMessageA", vec![RESULT, 0, 0, 0, 1]), ("ExitProcess", vec![7])] {
            let mut inner = Vec::new();
            for a in args.iter().rev() {
                inner.extend(push(*a));
            }
            inner.extend(call_slot(0));
            inner.extend([0xb8, 0x99, 0, 0, 0, 0xc3]); // mov eax, 0x99; ret (not reached)
            let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
            let seen2 = seen.clone();
            let mut m = nested_machine(&inner, &[name, "ExitProcess"], move |uc| {
                let (eip, _, ok) = bare_nested(uc);
                let pending = uc.get_data_mut().pending.take();
                let exit7 = matches!(pending, Some(Action::Exit(7)));
                let r = call_guest(uc, INNER, &[]);
                let pending2 = uc.get_data_mut().pending.take().is_some();
                *seen2.borrow_mut() = Some((eip, ok, pending.is_some(), exit7, r, pending2));
                let _ = uc.emu_stop();
            });
            let _ = m.step(1_000_000);
            let stub = crate::machine::STUB_BASE + 16;
            let (eip, ok, pending, exit7, r, pending2) = seen.borrow_mut().take().unwrap();
            assert_eq!((eip, ok, pending), (stub, true, true), "{name}: Ok, but stopped at the stub");
            assert_eq!(exit7, name == "ExitProcess");
            assert_eq!(r, Err(NestedError::Yielded { eip: stub }), "{name}");
            assert!(pending2, "{name}: the action is left for the caller");
        }
    }

    /// Acceptance test for the DirectPlay callbacks (`docs/HYBRID.md` §2). The native port of
    /// `enum_sessions` (guest `0x46ca5e`) enumerates through `multiplayer::dplay_calls`, which
    /// calls the guest session callback with `Ctx::call` instead of going through the COM stub
    /// (that yields `Action::Call`, fatal in a nested call). Asserted: the port completes with no
    /// nested failure (no `Yielded`), the guest callback ran (here a stub at `SESSION_CALLBACK`
    /// answering FALSE) and the session count (0: there is no network, so only
    /// the DPESC_TIMEDOUT callback is made) is stored at `out`.
    #[test]
    fn native_enum_sessions_runs_the_guest_callback_without_yielding() {
        use rl_game::layout::multiplayer::{DPLAY_OBJECT, SESSION_CALLBACK};
        const DEST: u32 = 0x404000;
        const OUT: u32 = 0x403008;
        const CALLED: u32 = 0x403010;
        let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
        let seen2 = seen.clone();
        let mut m = nested_machine(&[0xc3], &["ExitProcess"], move |uc| {
            crate::dplay::create(uc, DPLAY_OBJECT.addr);
            // inc dword [CALLED]; xor eax, eax; ret 0x10 (BOOL CALLBACK, four arguments)
            let mut cb = vec![0xff, 0x05];
            cb.extend(CALLED.to_le_bytes());
            cb.extend([0x31, 0xc0, 0xc2, 0x10, 0x00]);
            wr_bytes(uc, SESSION_CALLBACK, &cb);
            wr32(uc, OUT, 0xffff_ffff);
            let esp = reg(uc, RegisterX86::ESP);
            {
                let mut b = crate::native::UcBackend { uc, touched: false };
                let mut ctx = rl_game::port::Ctx::new(&mut b, esp);
                rl_game::multiplayer::enum_sessions(&mut ctx, DEST, OUT);
            }
            let failure = uc.get_data_mut().nested_failure.clone();
            *seen2.borrow_mut() = Some((failure, rd32(uc, CALLED), rd32(uc, OUT)));
            let _ = uc.emu_stop();
        });
        let _ = m.step(0);
        let (failure, called, out) = seen.borrow_mut().take().expect("the hook ran");
        assert_eq!(failure, None, "EnumSessions from a native port must not fail the nested call");
        assert_eq!(called, 1, "the guest session callback ran once (DPESC_TIMEDOUT)");
        assert_eq!(out, 0, "the session count is stored");
    }

    /// The outer `step` slice can expire while a nested callee runs (only possible in tests: the
    /// game runs `step(0)`). A bare nested `emu_start` then returns Ok in the middle of the
    /// callee; `call_guest` reports it.
    #[test]
    fn nested_call_survives_the_outer_time_slice() {
        // mov ecx, 30_000_000; l: inc eax; dec ecx; jnz l; ret
        let mut inner = vec![0xb9];
        inner.extend_from_slice(&30_000_000u32.to_le_bytes());
        inner.extend([0x40, 0x49, 0x75, 0xfc, 0xc3]);
        let raw = std::rc::Rc::new(std::cell::Cell::new((0, 0, false)));
        let got = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (raw2, got2) = (raw.clone(), got.clone());
        let mut m = nested_machine(&inner, &["ExitProcess"], move |uc| {
            let first = got2.borrow().is_none();
            set_reg(uc, RegisterX86::EAX, 0);
            if first {
                raw2.set(bare_nested(uc));
                set_reg(uc, RegisterX86::EAX, 0);
            }
            let r = call_guest(uc, INNER, &[]);
            set_reg(uc, RegisterX86::EAX, *r.as_ref().unwrap_or(&0));
            got2.borrow_mut().get_or_insert(r);
        });
        let (code, slices) = run_slices(&mut m, 1_000);
        let (eip, eax, ok) = raw.get();
        eprintln!("bare nested call under step(1000): ok={ok} eip={eip:#x} eax={eax}; outer slices: {slices}");
        assert!(ok && eip != NESTED_RET && eax < 30_000_000, "a bare emu_start is cut off but returns Ok");
        assert_eq!(code, 0);
        // The slice was used up by the bare call, so the helper's own call completed.
        assert_eq!(*got.borrow(), Some(Ok(30_000_000)));
        // A slice that expires inside the helper's call is reported.
        let mut m = nested_machine(&inner, &["ExitProcess"], |uc| {
            set_reg(uc, RegisterX86::EAX, 0);
            let r = call_guest(uc, INNER, &[]);
            assert!(matches!(r, Err(NestedError::Interrupted { eip }) if (INNER..INNER + 10).contains(&eip)), "{r:?}");
            let _ = uc.emu_stop();
        });
        let _ = m.step(1_000);
    }

    /// Runs with `step(0)` (machines with native hooks refuse time slices) until the guest exits.
    fn run0(m: &mut Machine) -> Result<u32, String> {
        for _ in 0..1000 {
            if let Some(c) = m.step(0).map_err(|e| e.to_string())? {
                return Ok(c);
            }
        }
        Err("did not exit".into())
    }

    type Seen = std::rc::Rc<std::cell::RefCell<Vec<Result<u32, NestedError>>>>;

    /// `LEAF` calls `INNER` through `call_guest`; a native hook at `INNER` recurses through
    /// `call_guest` until `limit` (if any) and returns the number of levels below it. The
    /// guest body of `INNER` (`xor eax, eax; ret`) ends the recursion. Hooks ignore errors.
    fn recursive_machine(limit: Option<u32>) -> (Machine, Seen) {
        let seen: Seen = Default::default();
        let seen2 = seen.clone();
        let mut m = nested_machine(&[0x31, 0xc0, 0xc3], &["ExitProcess"], move |uc| {
            let r = call_guest(uc, INNER, &[]);
            set_reg(uc, RegisterX86::EAX, *r.as_ref().unwrap_or(&0xdead));
            seen2.borrow_mut().push(r);
        });
        let seen3 = seen.clone();
        add_native_hook(&mut m.uc, INNER, move |uc, _, _| {
            if limit.is_some_and(|l| uc.get_data().nested_depth >= l) {
                return;
            }
            let r = call_guest(uc, INNER, &[]);
            set_reg(uc, RegisterX86::EAX, r.as_ref().map_or(0, |v| v + 1));
            seen3.borrow_mut().push(r);
            let esp = reg(uc, RegisterX86::ESP);
            let ret = rd32(uc, esp);
            set_reg(uc, RegisterX86::ESP, esp + 4);
            let _ = uc.set_pc(ret.into());
        })
        .unwrap();
        (m, seen)
    }

    #[test]
    fn call_guest_nests_up_to_the_limit() {
        let (mut m, seen) = recursive_machine(Some(MAX_NESTED));
        assert_eq!(run0(&mut m), Ok(0));
        assert_eq!(rd32(&m.uc, RESULT), MAX_NESTED - 1);
        assert_eq!(seen.borrow().len() as u32, MAX_NESTED);
        assert!(seen.borrow().iter().all(|r| r.is_ok()));
        assert_eq!(m.uc.get_data().nested_depth, 0);
    }

    /// Past the limit Unicorn would crash the process; `call_guest` refuses instead, and the
    /// refusal reaches every enclosing call and `step` although every hook ignores it.
    #[test]
    fn call_guest_refuses_to_nest_past_the_limit() {
        let (mut m, seen) = recursive_machine(None);
        let r = run0(&mut m);
        assert!(r.as_ref().is_err_and(|e| e.contains("TooDeep")), "{r:?}");
        let seen = seen.borrow();
        assert_eq!(seen.len() as u32, MAX_NESTED + 1); // LEAF and 60 levels of INNER
        assert_eq!(seen[0], Err(NestedError::TooDeep { depth: MAX_NESTED }));
        assert!(seen[1..].iter().all(|r| matches!(r, Err(NestedError::Poisoned { .. }))), "{seen:?}");
        assert!(m.step(0).is_err(), "sticky");
    }

    /// A hook that ignores a failed nested call and returns normally: the guest would carry on
    /// (and exit cleanly here); `step` fails instead.
    #[test]
    fn ignored_nested_failure_stops_the_machine() {
        let mut m = nested_machine(&[0xa1, 0, 0, 0, 0, 0xc3], &["ExitProcess"], |uc| {
            let r = call_guest(uc, INNER, &[]);
            assert!(matches!(r, Err(NestedError::Fault { .. })), "{r:?}");
            set_reg(uc, RegisterX86::EAX, 5);
        });
        let r = run0(&mut m);
        assert!(r.as_ref().is_err_and(|e| e.contains("Fault")), "{r:?}");
        assert_ne!(rd32(&m.uc, RESULT), 5);
    }

    /// A hook that calls `emu_stop` after a yielded nested call: the driver must not act on the
    /// leftover action and resume the half-run callee.
    #[test]
    fn stopped_after_a_yielded_nested_call_the_driver_does_not_resume() {
        let mut inner = Vec::new();
        for a in [1, 0, 0, 0, RESULT] {
            inner.extend(push(a));
        }
        inner.extend(call_slot(0));
        inner.extend([0xc7, 0x05, 0x04, 0x30, 0x40, 0x00, 1, 0, 0, 0, 0xc3]); // mov [COUNTER], 1; ret
        let mut m = nested_machine(&inner, &["PeekMessageA", "ExitProcess"], |uc| {
            let r = call_guest(uc, INNER, &[]);
            assert!(matches!(r, Err(NestedError::Yielded { .. })), "{r:?}");
            let _ = uc.emu_stop();
        });
        let r = m.step(0);
        assert!(r.as_ref().is_err_and(|e| e.to_string().contains("Yielded")), "{r:?}");
        assert!(m.uc.get_data().pending.is_some(), "the action is not taken");
        assert!(m.step(0).is_err(), "sticky");
        assert_eq!(rd32(&m.uc, COUNTER), 0, "the callee was not resumed");
    }

    // ---- P4-05: stackful coroutines (`corosensei`) and Unicorn ----

    type Co = corosensei::Coroutine<*mut Uc<'static>, (), u32>;

    /// A coroutine that runs the guest function `INNER` to its return, suspending each time the
    /// guest stops on a yielding import (every `emu_start` has returned by then).
    fn guest_coroutine() -> Co {
        Co::new(|y, mut uc| {
            // SAFETY (here and below): `uc` is the pointer of the last resume, whose caller
            // does not touch the machine until this coroutine suspends.
            let esp = unsafe { reg(&*uc, RegisterX86::ESP) };
            unsafe {
                wr32(&mut *uc, esp - 4, NESTED_RET);
                set_reg(&mut *uc, RegisterX86::ESP, esp - 4);
            }
            let mut pc = INNER;
            loop {
                unsafe { (*uc).emu_start(pc.into(), NESTED_RET.into(), 0, 0) }.unwrap();
                let Some(Action::Resume { pc: p, set_eax }) = (unsafe { (*uc).get_data_mut().pending.take() }) else {
                    break;
                };
                uc = y.suspend(());
                let uc = unsafe { &mut *uc };
                set_reg(uc, RegisterX86::EAX, set_eax.unwrap());
                uc.get_data_mut().skip_once = Some(p);
                pc = p;
            }
            unsafe { reg(&*uc, RegisterX86::EAX) }
        })
    }

    /// `INNER` calls `PeekMessageA` five times and answers the sum of what it returned plus 0x100;
    /// `LEAF` counts its calls.
    fn peeking_machine() -> Machine {
        let mut code = vec![0xc3];
        at(&mut code, LEAF, &[0xff, 0x05, 0x04, 0x30, 0x40, 0x00, 0xc3]);
        let mut inner = vec![0x53, 0xbb, 0, 1, 0, 0]; // push ebx; mov ebx, 0x100
        for _ in 0..5 {
            for a in [1, 0, 0, 0, RESULT + 0x40] {
                inner.extend(push(a));
            }
            inner.extend(call_slot(0));
            inner.extend([0x01, 0xc3]); // add ebx, eax
        }
        inner.extend([0x89, 0xd8, 0x5b, 0xc3]); // mov eax, ebx; pop ebx; ret
        at(&mut code, INNER, &inner);
        machine(&code, &["PeekMessageA", "ExitProcess"])
    }

    /// A nested guest call that yields can be suspended: between two resumes the driver's own
    /// stack runs the CPU elsewhere (a debug console call, which saves the registers), changes
    /// the host state, and even moves the machine.
    #[test]
    fn coroutine_suspends_a_nested_guest_call() {
        let mut m = peeking_machine();
        let mut co = guest_coroutine();
        let mut yields = 0;
        let eax = loop {
            match co.resume(&raw mut m.uc) {
                corosensei::CoroutineResult::Return(v) => break v,
                corosensei::CoroutineResult::Yield(()) => yields += 1,
            }
            assert!(crate::debug::call_guest(&mut m.uc, LEAF, [0; 4], &[]).is_ok());
            if yields == 2 {
                crate::input::post(crate::core::AsCore::core_mut(&mut m.uc), 0x200, 0, 0);
            }
            m = *Box::new(m);
        };
        assert_eq!((yields, eax), (5, 0x101), "one message among five polls");
        assert_eq!(rd32(&m.uc, COUNTER), 5);
    }

    /// Two coroutines, both inside a nested guest call on one machine's CPU, with the registers
    /// saved around each turn: Unicorn keeps no state of a run that has stopped.
    #[test]
    fn two_coroutines_take_turns_on_one_cpu() {
        let mut m = peeking_machine();
        let esp = reg(&m.uc, RegisterX86::ESP);
        let mut turns: Vec<_> = (0..2u32)
            .map(|i| {
                set_reg(&mut m.uc, RegisterX86::ESP, esp - 0x400 * i);
                let mut regs = m.uc.context_alloc().unwrap();
                m.uc.context_save(&mut regs).unwrap();
                (guest_coroutine(), regs, None)
            })
            .collect();
        while turns.iter().any(|t| t.2.is_none()) {
            for (co, regs, done) in turns.iter_mut().filter(|t| t.2.is_none()) {
                m.uc.context_restore(regs).unwrap();
                *done = co.resume(&raw mut m.uc).as_return();
                m.uc.context_save(regs).unwrap();
            }
        }
        assert!(turns.iter().all(|t| t.2 == Some(0x100)));
    }

    /// A panic in a coroutine reaches whoever resumed it, and a suspended one that is dropped
    /// unwinds its stack (its locals are dropped).
    #[test]
    fn coroutine_panics_propagate_and_dropping_unwinds() {
        struct Flag(std::rc::Rc<std::cell::Cell<bool>>);
        impl Drop for Flag {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }
        let mut co = corosensei::Coroutine::<(), (), ()>::new(|y, ()| {
            y.suspend(());
            panic!("in the coroutine");
        });
        assert!(co.resume(()).as_yield().is_some());
        let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| co.resume(()))).unwrap_err();
        assert_eq!(e.downcast_ref::<&str>(), Some(&"in the coroutine"));
        assert!(co.done());

        let dropped = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = Flag(dropped.clone());
        let mut co = corosensei::Coroutine::<(), (), ()>::new(move |y, ()| {
            let _flag = flag;
            y.suspend(());
        });
        assert!(co.resume(()).as_yield().is_some());
        assert!(!dropped.get());
        drop(co);
        assert!(dropped.get());
    }

    /// Dynamic side of the ABI survey (`docs/HYBRID.md` §3): runs each function of the default
    /// sample of `tools/abi_survey.py` (plus the two ESI-output helpers) on the real executable
    /// twice: with every register and six stack arguments pointing at distinct zeroed heap
    /// blocks, then set to small distinct integers. Reports the ESP change and which registers
    /// differ on return. Functions that fault on these made-up inputs are reported as such.
    #[test]
    #[ignore = "survey; needs RL_INSTALL"]
    fn abi_registers_on_the_real_exe() {
        let Some(dir) = std::env::var_os("RL_INSTALL") else {
            eprintln!("skipped: RL_INSTALL not set");
            return;
        };
        let dir = std::path::Path::new(&dir);
        let user = std::env::temp_dir().join(format!("rl-abi-{}", std::process::id()));
        std::fs::create_dir_all(&user).unwrap();
        let funcs: [u32; 32] = [
            0x401729, 0x4022c8, 0x40f8aa, 0x4237ff, 0x428ef1, 0x42eba4, 0x43b30b, 0x43ed0e, 0x440d5e, 0x457e6c,
            0x459454, 0x45a60c, 0x45ea7c, 0x46006c, 0x46799c, 0x46b01e, 0x46bc36, 0x46eaf8, 0x4704dc, 0x47149d,
            0x4738e0, 0x475431, 0x4781e8, 0x47c7ca, 0x47d220, 0x489f39, 0x489f76, 0x48adb3, 0x48ba96, 0x492525,
            0x47cd08, 0x47ce1c,
        ];
        let regs = [
            ("eax", RegisterX86::EAX),
            ("ebx", RegisterX86::EBX),
            ("ecx", RegisterX86::ECX),
            ("edx", RegisterX86::EDX),
            ("esi", RegisterX86::ESI),
            ("edi", RegisterX86::EDI),
            ("ebp", RegisterX86::EBP),
        ];
        for (f, small) in funcs.iter().flat_map(|f| [(*f, false), (*f, true)]) {
            let mut m = Machine::new(&dir.join("RISING.EXE"), dir, dir, &user).unwrap();
            let uc = &mut m.uc;
            let block = |k: u32| if small { k + 1 } else { crate::machine::HEAP_BASE + 0x40_0000 + k * 0x1_0000 };
            for (k, (_, r)) in regs.iter().enumerate() {
                set_reg(uc, *r, block(k as u32));
            }
            let mut esp = reg(uc, RegisterX86::ESP) - 0x100;
            for k in (0..6).rev() {
                esp -= 4;
                wr32(uc, esp, block(10 + k));
            }
            esp -= 4;
            wr32(uc, esp, NESTED_RET);
            set_reg(uc, RegisterX86::ESP, esp);
            let r = uc.emu_start(f.into(), NESTED_RET.into(), 0, 5_000_000);
            let eip = reg(uc, RegisterX86::EIP);
            let done = r.is_ok() && eip == NESTED_RET && uc.get_data().pending.is_none();
            let changed: Vec<&str> = regs
                .iter()
                .enumerate()
                .filter(|(k, (_, r))| reg(uc, *r) != block(*k as u32))
                .map(|(_, (n, _))| *n)
                .collect();
            if done {
                let pop = reg(uc, RegisterX86::ESP) as i64 - esp as i64 - 4;
                eprintln!(
                    "{f:#x} {} returned: ret {pop}, changed {}",
                    if small { "ints" } else { "ptrs" },
                    changed.join(",")
                );
            } else {
                eprintln!("{f:#x} {} did not return ({r:?}, eip={eip:#x})", if small { "ints" } else { "ptrs" });
            }
        }
        // 0x47cd08 returns a second value in ESI: ESI += [ESI + 4 * index(ECX)].
        let mut m = Machine::new(&dir.join("RISING.EXE"), dir, dir, &user).unwrap();
        let p = crate::machine::HEAP_BASE + 0x40_0000;
        wr32(&mut m.uc, p + 20, 0x40);
        set_reg(&mut m.uc, RegisterX86::ECX, 5);
        set_reg(&mut m.uc, RegisterX86::ESI, p);
        let esp = reg(&m.uc, RegisterX86::ESP) - 0x100;
        wr32(&mut m.uc, esp, NESTED_RET);
        set_reg(&mut m.uc, RegisterX86::ESP, esp);
        m.uc.emu_start(0x47cd08, NESTED_RET.into(), 0, 1000).unwrap();
        assert_eq!(reg(&m.uc, RegisterX86::EIP), NESTED_RET);
        assert_eq!(reg(&m.uc, RegisterX86::ESI), p + 0x40);
        eprintln!("0x47cd08: ESI output confirmed");
    }
}
