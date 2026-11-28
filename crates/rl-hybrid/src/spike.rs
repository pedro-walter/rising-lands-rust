//! P2-01 spike: native replacement hooks on the guest CPU.
//!
//! Test-only except for the feature-gated RNG replacement. `P2-03` will replace
//! these experiments with the real `#[port]` registry.

use crate::machine::{Uc, rd32, reg, set_reg, wr_bytes, wr32};
use unicorn_engine::RegisterX86;

/// Guest address of the Park-Miller RNG and of its seed.
pub const RNG: u32 = 0x4704dc;
pub const SEED: u32 = 0x497164;

/// Install the feature-gated replacement of the Park-Miller RNG.
///
/// The original restores EBX, ECX and EDX around its divisions, so a plain `ret`
/// at the entry plus a code hook that writes EAX, the seed and the status flags
/// is enough: no stack manipulation or EIP change is needed. This is called from
/// `Machine::new` before the first `emu_start`, so there is no TB to invalidate.
pub fn install_rng(uc: &mut Uc<'_>) -> Result<(), String> {
    uc.add_code_hook(RNG as u64, RNG as u64, |uc, _, _| {
        let mut seed = rd32(uc, SEED);
        let d = rl_game::rng::step_detail(&mut seed);
        wr32(uc, SEED, seed);
        set_reg(uc, RegisterX86::EAX, d.value);
        let flags = if d.adjusted {
            rl_game::rng::flags_adjusted(d.value.wrapping_sub(0x7fffffff))
        } else {
            rl_game::rng::flags_test(d.value)
        };
        let eflags = reg(uc, RegisterX86::EFLAGS);
        set_reg(uc, RegisterX86::EFLAGS, (eflags & !rl_game::rng::STATUS_MASK) | flags);
    })
    .map_err(|e| format!("rng code hook: {e:?}"))?;
    wr_bytes(uc, RNG, &[0xc3]);
    uc.ctl_remove_cache(RNG.into(), (RNG + 1).into()).map_err(|e| format!("rng cache flush: {e:?}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::Machine;
    use crate::machine::testing::{machine, run_to_exit};
    use crate::pe::testing::slot;
    use std::time::Instant;

    const CALLER: u32 = 0x401000;
    const LEAF: u32 = 0x401100;
    const INNER: u32 = 0x401200;
    const IMPORTER: u32 = 0x401300;
    const SENTINEL: u32 = 0x4014f0;
    const COUNTER: u32 = 0x403004;
    const RESULT: u32 = 0x403000;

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
    #[cfg(feature = "native-rng")]
    fn installed_rng_hook_advances_the_seed_and_flags() {
        let mut uc = crate::machine::testing::bare_uc();
        wr_bytes(&mut uc, RNG, &[0xc3]);
        // Installed after the bytes are in place, like in `Machine::new`.
        install_rng(&mut uc).unwrap();
        for (seed, want, flags) in [(1, 0x41a7, 0x2), (0x1f31d, 0x7ffff4eb, 0x17)] {
            wr32(&mut uc, SEED, seed);
            set_reg(&mut uc, RegisterX86::EDX, 0x2222);
            set_reg(&mut uc, RegisterX86::EFLAGS, 0x2);
            let esp = reg(&uc, RegisterX86::ESP);
            set_reg(&mut uc, RegisterX86::ESP, esp - 4);
            wr32(&mut uc, esp - 4, 0x401000);
            uc.emu_start(RNG.into(), 0x401000, 0, 0).unwrap();
            set_reg(&mut uc, RegisterX86::ESP, esp);
            assert_eq!(rd32(&uc, SEED), want);
            assert_eq!(reg(&uc, RegisterX86::EAX), want);
            assert_eq!(reg(&uc, RegisterX86::EDX), 0x2222);
            assert_eq!(reg(&uc, RegisterX86::EFLAGS), flags);
        }
    }
}
