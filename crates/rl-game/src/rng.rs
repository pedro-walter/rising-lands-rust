//! The game's Park-Miller RNG, guest `0x4704dc`.
//!
//! The original uses unsigned division and a signed `jg` test on the unadjusted
//! result. When the adjustment runs, the flags returned to the caller come from
//! the `add`, not from the test; `step_detail` keeps track of that for hook
//! callers that have to reproduce EFLAGS exactly.

use crate::bridge::{Part, Reader, Writer};
use crate::port::{Ctx, port};

/// The random numbers' state: Park-Miller 16807 mod 2^31-1. Not saved (C11 in `docs/FIXES.md`,
/// `docs/re/THIEF.md`). The original keeps it at `0x497164` (`rng.seed` in the digest's table).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rng {
    pub seed: u32,
}

impl Part for Rng {
    fn fields(&self) -> &'static [&'static str] {
        &["rng.seed"]
    }

    fn size(&self, _: &str) -> u32 {
        4
    }

    fn read(&mut self, _: &str, r: &mut Reader) {
        self.seed = r.u32(0);
    }

    fn write(&self, _: &str, w: &mut Writer) {
        w.u32(0, self.seed);
    }
}

/// The guest RNG: advances the seed and returns it, with the status flags the
/// original leaves (EBX, ECX and EDX are saved and restored by the original, so they are not
/// outputs). Rust callers use [`rand`].
#[port(0x4704dc, abi = "-> eax, flags", check = 0xa977_b687)]
pub fn rand_with_flags(ctx: &mut Ctx) -> (u32, u32) {
    let d = step_detail(&mut ctx.state_mut().rng.seed);
    let flags = if d.adjusted { flags_adjusted(d.value.wrapping_sub(0x7fffffff)) } else { flags_test(d.value) };
    (d.value, flags)
}

/// The next random value (guest `0x4704dc`).
pub fn rand(ctx: &mut Ctx) -> u32 {
    rand_with_flags(ctx).0
}

const CF: u32 = 1 << 0;
const PF: u32 = 1 << 2;
const AF: u32 = 1 << 4;
const ZF: u32 = 1 << 6;
const SF: u32 = 1 << 7;
const OF: u32 = 1 << 11;
/// Status bits the guest RNG changes; other EFLAGS bits are preserved.
pub const STATUS_MASK: u32 = CF | PF | AF | ZF | SF | OF;

pub struct Step {
    pub value: u32,
    /// The original added `0x7fffffff` after its signed `jg` test failed.
    pub adjusted: bool,
}

/// Advances the seed and returns the new value (EAX). The caller's EDX is
/// preserved by the original, so it is not an output here.
pub fn step(seed: &mut u32) -> u32 {
    step_detail(seed).value
}

/// As [`step`], but also reports which path set the returned EFLAGS.
pub fn step_detail(seed: &mut u32) -> Step {
    let old = *seed;
    let raw = old.wrapping_rem(0x1f31d).wrapping_mul(0x41a7).wrapping_sub((old / 0x1f31d).wrapping_mul(0xb14));
    let adjusted = (raw as i32) <= 0;
    *seed = if adjusted { raw.wrapping_add(0x7fffffff) } else { raw };
    Step { value: *seed, adjusted }
}

/// The status bits left by the guest's final `test eax, eax`.
pub fn flags_test(value: u32) -> u32 {
    parity(value) | sign_zero(value)
}

/// The status bits left by `add eax, 0x7fffffff` when the adjustment ran.
pub fn flags_adjusted(raw: u32) -> u32 {
    let b = 0x7fffffffu32;
    let (sum, carry) = raw.overflowing_add(b);
    let mut f = parity(sum) | sign_zero(sum);
    if carry {
        f |= CF;
    }
    if (raw ^ b ^ sum) & 0x10 != 0 {
        f |= AF;
    }
    if (raw ^ sum) & (b ^ sum) & 0x8000_0000 != 0 {
        f |= OF;
    }
    f
}

fn parity(v: u32) -> u32 {
    if v.to_le_bytes()[0].count_ones().is_multiple_of(2) { PF } else { 0 }
}

fn sign_zero(v: u32) -> u32 {
    let mut f = 0;
    if v == 0 {
        f |= ZF;
    }
    if v & 0x8000_0000 != 0 {
        f |= SF;
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_matches_the_exe() {
        let mut seed = 1;
        let got: Vec<u32> = (0..5).map(|_| step(&mut seed)).collect();
        assert_eq!(got, [0x41a7, 0x10d63af1, 0x60b7acd9, 0x3ab50c2a, 0x4431b782]);
    }

    #[test]
    fn boundary_seeds_match_the_exe() {
        for (seed, want) in [
            (0, 0x7fffffff),
            (0x1f31d, 0x7ffff4eb),
            (0x7fffffff, 0x7fffffff),
            (0x8000_0000, 0x41a7),
            (0xffff_ffff, 0x41a7),
            (0x1234_5678, 0x2a18e99e),
        ] {
            let mut s = seed;
            assert_eq!(step(&mut s), want, "{seed:#x}");
        }
    }

    #[test]
    fn flags_match_the_test_and_add_paths() {
        // EFLAGS observed by calling the original at 0x4704dc (0x2 is bit 1).
        assert_eq!(0x2 | flags_test(0x41a7), 0x2);
        assert_eq!(0x2 | flags_test(0x7fffffff), 0x6);
        for (seed, want) in [(0, 0x6), (0x1f31d, 0x17), (0x7ffffffe, 0x13)] {
            let mut s = seed;
            let d = step_detail(&mut s);
            assert!(d.adjusted, "{seed:#x}");
            assert_eq!(0x2 | flags_adjusted(d.value.wrapping_sub(0x7fffffff)), want, "{seed:#x}");
        }
    }

    #[test]
    fn rand_advances_the_seed_and_sign_flags_are_derived() {
        let mut b = crate::port::testing::FlatBackend::default();
        let mut ctx = b.ctx();
        ctx.state_mut().rng.seed = 1;
        assert_eq!(rand(&mut ctx), 0x41a7);
        assert_eq!(ctx.state().rng.seed, 0x41a7);
        assert_eq!(flags_test(0), PF | ZF);
        assert_eq!(flags_test(0x8000_0000), PF | SF);
        // 0x7fffffff + 0x7fffffff = 0xfffffffe: signed overflow, no carry, odd parity.
        assert_eq!(flags_adjusted(0x7fff_ffff), SF | OF | AF);
        // 0x80000001 + 0x7fffffff wraps to zero.
        assert_eq!(flags_adjusted(0x8000_0001), CF | PF | AF | ZF);
    }
}

/// Guest `0x470520`: stores `x + 1` as the RNG seed. EAX is left holding the incremented value,
/// which no caller reads.
#[port(0x470520, abi = "eax=x:u32", check = 0x36a4_c788, clobbers = "eax, eflags")]
pub fn bump_seed(ctx: &mut Ctx, x: u32) {
    ctx.state_mut().rng.seed = x.wrapping_add(1);
}
