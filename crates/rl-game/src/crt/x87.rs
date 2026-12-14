//! x87 helpers of the math library: `acos`, logarithms and the pieces they are built from. Their arguments and
//! results are on the FPU stack; the arithmetic is [`rl_mem::x87`]'s, rounded under the guest's
//! control word (the game runs with `0x127f`: 53-bit precision, round to nearest).

use crate::port::{Ctx, F80, Mem, Regs, port};
use rl_mem::x87::{Mode, ONE, Rel, ZERO, cc};

use super::fdiv::soft_atan;
use super::matherr::dispatch;

/// Bit 0 set: `fpatan` is done in software ([`soft_fpatan`]) instead of by the FPU. Clear in
/// every scenario.
pub const SOFT_FPATAN_FLAG: u32 = 0x0049_946c;
/// pi/2 as an 80-bit constant (the double value, low significand bits zero).
pub const HALF_PI: u32 = 0x0049_9048;
/// The error kind of a domain error, as `acos` passes it.
const DOMAIN: u8 = 1;

/// Guest `0x48d5ce`: `acos` of ST(0), replaced by the result. Computes sqrt(1 - x*x) with
/// [`sqrt_checked`] (error kind 1, domain) and, when that succeeded, pi/2 - atan2(x, root). EAX
/// keeps its upper half; the low half is the status word's high byte after the sign test and 0
/// (1 and stack residue after an error).
#[port(0x48d5ce, abi = "eax=ax:u32, st0=x:F80 -> eax, st0", check = 0xf409_0620, clobbers = "edi, eflags")]
pub fn acos(ctx: &mut Ctx, ax: u32, x: F80) -> (u32, F80) {
    let mut f = ctx.fpu();
    let r = f.round();
    f.push(x);
    // x copied, squared, then 1 - x*x in its place (the 1 is popped).
    f.push(x);
    f.set_st(0, x.mul(x, r));
    f.push(ONE);
    f.set_st(1, ONE.sub(f.st(1), r));
    f.pop();
    ctx.set_fpu(&f);
    let eax = ctx.with_stack(0x0, |ctx, _| sqrt_checked(ctx, (ax & !0xff) | DOMAIN as u32));
    if eax as u8 == 0 {
        // Stack: root, x. atan2(x, root), then pi/2 minus it.
        let mut f = ctx.fpu();
        f.xch(1);
        let (y, root) = (f.pop(), f.pop());
        ctx.set_fpu(&f);
        let a = ctx.with_stack(0x0, |ctx, _| fpatan(ctx, y, root));
        let mut f = ctx.fpu();
        let mut b = [0; 10];
        ctx.rd_bytes(HALF_PI, &mut b);
        let half_pi = F80::from_le_bytes(b);
        f.push(a);
        f.push(half_pi);
        f.set_st(1, half_pi.sub(a, f.round()));
        f.pop();
        ctx.set_fpu(&f);
    }
    let mut f = ctx.fpu();
    let v = f.pop();
    ctx.set_fpu(&f);
    (eax, v)
}

/// Guest `0x48c43e`: ST(0) truncated toward zero (`frndint` with the rounding control set to
/// chop for that one instruction; the control word is restored). The float-to-integer helper.
#[port(0x48c43e, abi = "st0=x:F80 -> st0", check = 0x3e21_1c7f, clobbers = "eflags")]
pub fn chop(_ctx: &mut Ctx, x: F80) -> F80 {
    x.round_to_int(Mode::Zero)
}

/// Guest `0x48fee7`: arctangent of ST(0)/ST(1) (`fpatan` after an exchange), both popped, the
/// result pushed. The FPU does it as Unicorn does, with a double `atan2` (`rl_mem::x87::atan2`, the same
/// on every host) on the two values rounded to double; with [`SOFT_FPATAN_FLAG`] bit 0 set, [`soft_fpatan`] does it.
#[port(0x48fee7, abi = "st0=y:F80, st1=x:F80 -> st0", check = 0xb069_891b, clobbers = "eflags")]
pub fn fpatan(ctx: &mut Ctx, y: F80, x: F80) -> F80 {
    if ctx.rd8(SOFT_FPATAN_FLAG) & 1 == 0 {
        return hardware_fpatan(y, x, ctx.fpu().round().mode);
    }
    // ST(0) = x, ST(1) = y after the exchange, as the software version expects them.
    let mut f = ctx.fpu();
    f.push(y);
    f.push(x);
    ctx.set_fpu(&f);
    soft_fpatan(ctx);
    let mut f = ctx.fpu();
    let v = f.pop();
    ctx.set_fpu(&f);
    v
}

/// The instruction: the arctangent of `y` / `x`, as Unicorn does it.
pub(super) fn hardware_fpatan(y: F80, x: F80, mode: Mode) -> F80 {
    F80::from_f64(rl_mem::x87::atan2(y.to_f64_mode(mode), x.to_f64_mode(mode)))
}

/// Guest `0x48ff4a`: tests ST(0) against 0. Not below 0: ST(0) replaced by its square root, EAX
/// low byte 0 (and the status word's high byte, after the test, in AH). Below 0 or a NaN: a
/// domain error for the kind in AL: ST(0) is popped (and ST(1) too unless the kind is 3) and
/// stored as a double, and [`math_error`] pushes its result; AL = 1, the upper half of EAX is
/// what the stack held below the frame.
#[port(0x48ff4a, abi = "eax=ax:u32 -> eax", check = 0x96f2_f290, clobbers = "edi, eflags")]
pub fn sqrt_checked(ctx: &mut Ctx, ax: u32) -> u32 {
    let mut f = ctx.fpu();
    let rel = f.st(0).compare(ZERO);
    f.set_cc(rel.cc());
    let low = (ax & 0xffff0000) | f.sw as u32;
    if f.sw & cc::C0 == 0 {
        if f.st(0).se & 0x8000 != 0 {
            // -0: Unicorn's fsqrt sets the condition codes to C2 for a negative operand.
            f.sw = (f.sw & !(cc::C3 | cc::C2 | cc::C1 | cc::C0)) | cc::C2;
        }
        let r = f.round();
        f.set_st(0, f.st(0).sqrt(r));
        ctx.set_fpu(&f);
        return low & 0xffff_ff00;
    }
    // The frame: saved EBP at entry-4, a slot at -8, the old AX at -12 (whose upper word is
    // whatever was there), the double at -20.
    let sp = ctx.sp();
    let mode = f.round().mode;
    let mut arg = f.pop().to_f64_mode(mode);
    ctx.wr16(sp.wrapping_sub(12), ax as u16);
    let kind = ctx.rd32(sp.wrapping_sub(12));
    if kind as u8 != 3 {
        arg = f.pop().to_f64_mode(mode);
    }
    ctx.set_fpu(&f);
    let bits = arg.to_bits();
    ctx.with_stack(8, |ctx, _| {
        ctx.call(0x0049_14c8, Regs { eax: kind, ..Regs::default() }, &[bits as u32, (bits >> 32) as u32, kind])
    });
    (kind & !0xff) | 1
}

/// Guest `0x4914c8`: raises math error `kind` (stack argument 2) for the double argument in stack
/// arguments 0-1, through the dispatch at `0x492440` with EAX = the error code and EDX = the
/// argument's address, and pushes the result rounded to double. Kinds 1-3 give code
/// `0x2040 | kind`; kind 4 with a negative argument gives +0 without a call; the others give
/// `0x8100 | kind`, or `0x1106` for kind 6 with a negative argument. EAX, EBX, EDX are kept.
#[port(0x4914c8, abi = "stack2=kind:u8", pop = 12, check = 0x6c52_0488, clobbers = "edi, eflags")]
pub fn math_error(ctx: &mut Ctx, kind: u8) {
    // The frame: saved EBP, EAX, EBX, EDX and 8 bytes of locals below the return address.
    let arg_addr = ctx.sp().wrapping_add(4);
    // `fldz; fcomp qword [arg]`: the condition codes stay set. True when 0 > arg.
    let negative = |ctx: &mut Ctx| {
        let bits = (ctx.rd32(arg_addr.wrapping_add(4)) as u64) << 32 | ctx.rd32(arg_addr) as u64;
        let arg = F80::from_f64(f64::from_bits(bits));
        let mut f = ctx.fpu();
        let rel = ZERO.compare(arg);
        f.push(ZERO);
        f.set_cc(rel.cc());
        f.pop();
        ctx.set_fpu(&f);
        rel == Rel::Greater
    };
    let code = match kind {
        1..=3 => Some(0x2040 | kind as u32),
        4 if negative(ctx) => None,
        _ if kind == 6 && negative(ctx) => Some(0x1100 | kind as u32),
        _ => Some(0x8100 | kind as u32),
    };
    let result = match code {
        Some(code) => {
            let v = ctx.with_stack(0x18, |ctx, _| dispatch(ctx, code, arg_addr, 0));
            let mode = ctx.fpu().round().mode;
            v.to_f64_mode(mode)
        }
        None => 0.0,
    };
    let mut f = ctx.fpu();
    f.push(F80::from_f64(result));
    ctx.set_fpu(&f);
}

/// Guest `0x491494`: `fpatan` in software. Pops x = ST(0), saves the FPU (which resets it to the
/// `fninit` state), runs the arctangent of y/x at `0x492240` on a fresh stack (y = the saved
/// ST(0), then x), and restores the FPU with the result in place of y and the routine's exception
/// bits ORed into the status word.
#[port(0x491494, abi = "", check = 0xa965_8865, clobbers = "eflags")]
pub fn soft_fpatan(ctx: &mut Ctx) {
    let mut saved = ctx.fpu();
    let x = saved.pop();
    let mut fresh = saved;
    fresh.cw = rl_mem::x87::CW_INIT;
    fresh.sw = 0;
    fresh.empty = 0xff;
    fresh.push(saved.st(0));
    fresh.push(x);
    ctx.set_fpu(&fresh);
    // push eax, then 0x76 bytes of locals.
    ctx.with_stack(0x7a, |ctx, _| soft_atan(ctx));
    let after = ctx.fpu();
    saved.set_st(0, after.st(0));
    saved.sw |= after.sw & 0xff;
    ctx.set_fpu(&saved);
}

/// Compares `a` with `b` as `fcom` does, setting the condition codes. Leaves the stack alone: for
/// what the original loads, compares and pops.
fn compare(ctx: &mut Ctx, a: F80, b: F80) -> Rel {
    let mut f = ctx.fpu();
    let rel = a.compare(b);
    f.set_cc(rel.cc());
    ctx.set_fpu(&f);
    rel
}

/// As [`compare`], for two doubles.
pub(super) fn compare_f64(ctx: &mut Ctx, a: f64, b: f64) -> Rel {
    compare(ctx, F80::from_f64(a), F80::from_f64(b))
}

/// Guest `0x4925ba`: the logarithm of ST(0): decimal when AL is 0xb, binary when 9, else natural.
/// AL = 0 then. Not above 0 (or a NaN): a math error of the kind in EAX, and AL = 1. AH is the
/// status word's high byte after the test.
#[port(0x4925ba, frame = 0x8, abi = "eax=kind:u32, st0=x:F80 -> eax, st0", check = 0x6ce1_2f1e, clobbers = "eflags")]
pub fn log(ctx: &mut Ctx, kind: u32, x: F80) -> (u32, F80) {
    let above = compare(ctx, x, ZERO) == Rel::Greater;
    let mut f = ctx.fpu();
    let mode = f.round().mode;
    // x is still on the stack when the status word is stored.
    f.push(x);
    let eax = kind & 0xffff_00ff | u32::from(f.sw & 0xff00);
    f.pop();
    if !above {
        let v = log_error(ctx, x.to_f64_mode(mode), eax);
        return (eax & !0xff | 1, v);
    }
    let unit = match kind as u8 {
        0xb => F80 { mant: 0x9a20_9a84_fbcf_f799, se: 0x3ffd },
        9 => ONE,
        _ => F80 { mant: 0xb172_17f7_d1cf_79ac, se: 0x3ffe },
    };
    let v = x.log2_times(unit, mode).unwrap_or_else(|| {
        // Above 0, but 0 as a double: `fyl2x` then leaves its two operands.
        f.push(unit);
        f.sw = f.sw & !(cc::C3 | cc::C1 | cc::C0) | cc::C2;
        ctx.set_fpu(&f);
        x
    });
    (eax & !0xff, v)
}

/// Guest `0x4925ff`: the decimal [`log`] of ST(0).
#[port(0x4925ff, abi = "eax=ax:u32, st0=x:F80 -> eax, st0", check = 0xb1b9_1ccf, clobbers = "eflags")]
pub fn log10(ctx: &mut Ctx, ax: u32, x: F80) -> (u32, F80) {
    __port_entry_log(ctx, ax & !0xff | 0xb, x)
}

/// Guest `0x4932bd`: a logarithm's math error: [`dispatch`] of `code`'s kind (its low 5 bits) for
/// the argument `lo`, `hi`, as a result out of range for 0 and a domain error otherwise (for
/// kind 8 always). EAX is kept.
#[port(
    0x4932bd,
    frame = 0x10,
    abi = "stack0=lo:u32, stack1=hi:u32, stack2=code:u32 -> st0",
    pop = 12,
    check = 0xd53f_221b,
    clobbers = "eflags"
)]
pub fn log_error_parts(ctx: &mut Ctx, lo: u32, hi: u32, code: u32) -> F80 {
    let kind = code & 0x1f;
    let zero = kind != 8 && hi << 1 == 0 && lo == 0;
    let arg = ctx.sp().wrapping_add(4);
    dispatch(ctx, kind | if zero { 0x1080 } else { 0x1040 }, arg, 0)
}

fn log_error(ctx: &mut Ctx, x: f64, code: u32) -> F80 {
    let (lo, hi) = halves(x);
    log_error_parts(ctx, lo, hi, code)
}

/// A double as the two dwords of a stack argument.
pub(super) fn halves(v: f64) -> (u32, u32) {
    (v.to_bits() as u32, (v.to_bits() >> 32) as u32)
}

/// The double of two dwords.
pub(super) fn joined(lo: u32, hi: u32) -> f64 {
    f64::from_bits(u64::from(hi) << 32 | u64::from(lo))
}

pub(super) fn rd_f64(ctx: &Ctx, addr: u32) -> f64 {
    joined(ctx.rd32(addr), ctx.rd32(addr.wrapping_add(4)))
}

pub(super) fn wr_f64(ctx: &mut Ctx, addr: u32, v: f64) {
    ctx.wr_bytes(addr, &v.to_le_bytes());
}

/// Guest `0x4932fa`: `modf` of the double `lo`, `hi`: the whole part stored at `whole`, the rest
/// in ST(0).
#[port(
    0x4932fa,
    abi = "stack0=lo:u32, stack1=hi:u32, stack2=whole:u32 -> st0",
    pop = 12,
    check = 0x9d8c_4da9,
    clobbers = "eflags"
)]
pub fn modf(ctx: &mut Ctx, lo: u32, hi: u32, whole: u32) -> F80 {
    let r = ctx.fpu().round();
    let x = F80::from_f64(joined(lo, hi));
    let int = x.round_to_int(Mode::Zero);
    wr_f64(ctx, whole, int.to_f64_mode(r.mode));
    x.sub(int, r)
}

/// Guest `0x492627`: `floor` of the double `lo`, `hi`, in ST(0).
#[port(
    0x492627,
    frame = 0x18,
    abi = "stack0=lo:u32, stack1=hi:u32 -> st0",
    pop = 8,
    check = 0x6c52_0488,
    clobbers = "eflags"
)]
pub fn floor(ctx: &mut Ctx, lo: u32, hi: u32) -> F80 {
    const MINUS_ONE: u32 = 0x0049_58dc;
    let whole = ctx.sp().wrapping_sub(0x18);
    let rest = modf(ctx, lo, hi, whole);
    if compare(ctx, ZERO, rest) == Rel::Greater {
        let r = ctx.fpu().round();
        let v = F80::from_f64(rd_f64(ctx, whole)).add(F80::from_f64(rd_f64(ctx, MINUS_ONE)), r);
        wr_f64(ctx, whole, v.to_f64_mode(r.mode));
    }
    F80::from_f64(rd_f64(ctx, whole))
}

/// Guest `0x4934da`: `frexp` of the double `lo`, `hi`: its significand from 1/2 to 1 in ST(0), its
/// binary exponent stored at `exp` (both 0 for 0).
#[port(
    0x4934da,
    abi = "stack0=lo:u32, stack1=hi:u32, stack2=exp:u32 -> st0",
    pop = 12,
    check = 0x2bf7_fbb9,
    clobbers = "eflags"
)]
pub fn frexp(ctx: &mut Ctx, lo: u32, hi: u32, exp: u32) -> F80 {
    let (mut e, mut high) = (0, hi);
    if hi << 1 != 0 || lo != 0 {
        e = (hi >> 20 & 0x7ff).wrapping_sub(0x3fe);
        high = hi & 0x800f_ffff | 0x3fe0_0000;
    }
    ctx.wr32(exp, e);
    F80::from_f64(joined(lo, high))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use crate::port::{Fpu, find};
    use rl_mem::x87::Round;

    const CW: u16 = 0x127f;

    fn backend(st: &[f64]) -> FlatBackend {
        let mut b = FlatBackend::default();
        b.mem.wr_bytes(HALF_PI, &F80::from_f64(std::f64::consts::FRAC_PI_2).to_le_bytes());
        b.fpu = Fpu { cw: CW, ..Fpu::default() };
        for v in st.iter().rev() {
            b.fpu.push(F80::from_f64(*v));
        }
        b
    }

    /// Runs the port at `addr` through its wrapper.
    fn run(b: &mut FlatBackend, addr: u32, regs: &mut Regs) {
        let mut ctx = b.ctx();
        regs.esp = ctx.sp();
        (find(addr).unwrap().call)(&mut ctx, regs);
    }

    #[test]
    fn acos_matches_the_double_computation() {
        for x in [0.6, 0.24253562503633297, std::f64::consts::FRAC_1_SQRT_2, 0.0, 1.0, -1.0, -0.3] {
            let mut b = backend(&[x, 7.0]);
            let mut regs = Regs { eax: 0x1234_5601, ..Regs::default() };
            run(&mut b, 0x48d5ce, &mut regs);
            let want = std::f64::consts::FRAC_PI_2 - rl_mem::x87::atan2(x, (1.0 - x * x).sqrt());
            assert_eq!(b.fpu.st(0).to_f64(), want, "acos {x}");
            assert_eq!((b.fpu.top(), b.fpu.st(1).to_f64()), (6, 7.0), "the stack below is kept");
            assert_eq!(regs.eax & 0xffff_00ff, 0x1234_0000);
        }
    }

    #[test]
    fn acos_out_of_domain_raises_the_math_error() {
        let mut b = backend(&[2.0]);
        crate::crt::matherr::testing::quiet_errors(&mut b.ctx());
        let mut regs = Regs::default();
        run(&mut b, 0x48d5ce, &mut regs);
        assert_eq!((regs.eax & 0xff, b.fpu.top(), b.fpu.st(0)), (1, 7, ZERO));
        assert_eq!(crate::crt::matherr::testing::errno(&mut b.ctx()), 0xd);
    }

    #[test]
    fn chop_truncates_toward_zero_and_keeps_the_control_word() {
        for (x, want) in [(2.75, 2.0), (-2.75, -2.0), (0.4, 0.0), (-0.4, -0.0), (7.0, 7.0)] {
            let mut b = backend(&[x, 3.0]);
            run(&mut b, 0x48c43e, &mut Regs::default());
            assert_eq!(b.fpu.st(0), F80::from_f64(want), "chop {x}");
            assert_eq!((b.fpu.top(), b.fpu.st(1).to_f64(), b.fpu.cw), (6, 3.0, CW));
        }
    }

    #[test]
    fn sqrt_checked_paths() {
        let mut b = backend(&[0.64, 0.6]);
        let mut regs = Regs { eax: 0xabcd_0001, ..Regs::default() };
        run(&mut b, 0x48ff4a, &mut regs);
        assert_eq!(regs.eax, 0xabcd_3000);
        assert_eq!((b.fpu.st(0).to_f64(), b.fpu.st(1).to_f64()), (0.8, 0.6));
        let mut b = backend(&[-0.0]);
        run(&mut b, 0x48ff4a, &mut Regs::default());
        assert_eq!((b.fpu.st(0), b.fpu.sw & 0x4700), (F80::from_f64(-0.0), cc::C2));
        // Kind 3 pops only ST(0) before the error call.
        let mut b = backend(&[-1.0, 5.0]);
        crate::crt::matherr::testing::quiet_errors(&mut b.ctx());
        let mut regs = Regs { eax: 3, ..Regs::default() };
        run(&mut b, 0x48ff4a, &mut regs);
        assert_eq!((regs.eax & 0xff, b.fpu.st(0), b.fpu.st(1).to_f64()), (1, ZERO, 5.0));
    }

    #[test]
    fn fpatan_in_hardware_and_in_software() {
        let mut b = backend(&[1.0, -1.0]);
        run(&mut b, 0x48fee7, &mut Regs::default());
        assert_eq!((b.fpu.top(), b.fpu.st(0).to_f64()), (7, rl_mem::x87::atan2(1.0, -1.0)));
        // In software: the FPU is saved, and restored with the result in place of y. (y = 0 is
        // left to the instruction.)
        let mut b = backend(&[0.0, -2.0]);
        b.mem.wr8(SOFT_FPATAN_FLAG, 1);
        run(&mut b, 0x48fee7, &mut Regs::default());
        assert_eq!((b.fpu.cw, b.fpu.top(), b.fpu.st(0).to_f64()), (CW, 7, std::f64::consts::PI));
    }

    #[test]
    fn math_error_codes() {
        // Kind 4 with a negative argument gives +0 and no error; the others raise one.
        const INFINITY: u32 = 0x0049_5b48;
        let inf = f64::INFINITY;
        for (kind, arg, want, errno) in [
            (4u8, -2.0f64, 0.0, 0),
            (4, 2.0, inf, 0xe),
            (6, -2.0, -inf, 0xe),
            (6, 2.0, inf, 0xe),
            (1, 0.5, 0.0, 0xd),
            (0, 1.0, inf, 0xe),
        ] {
            let mut b = backend(&[9.0]);
            let mut ctx = b.ctx();
            crate::crt::matherr::testing::quiet_errors(&mut ctx);
            wr_f64(&mut ctx, INFINITY, inf);
            let sp = ctx.sp();
            wr_f64(&mut ctx, sp + 4, arg);
            ctx.wr32(sp + 12, kind as u32);
            let mut regs = Regs { esp: sp, eax: 0x55, ..Regs::default() };
            (find(0x4914c8).unwrap().call)(&mut ctx, &mut regs);
            let f = ctx.fpu();
            assert_eq!((f.top(), f.st(0).to_f64(), f.st(1).to_f64()), (6, want, 9.0), "kind {kind}");
            assert_eq!(crate::crt::matherr::testing::errno(&mut ctx), errno, "kind {kind}");
            assert_eq!((regs.eax, ctx.failed()), (0x55, None));
        }
        assert_eq!(find(0x4914c8).unwrap().pop, 12);
        assert_eq!(Round::from_cw(CW).bits, 53);
    }

    #[test]
    fn logarithms_and_their_errors() {
        const INFINITY: u32 = 0x0049_5b48;
        let log = |addr: u32, kind: u32, x: f64| {
            let mut b = backend(&[x, 3.0]);
            let mut ctx = b.ctx();
            crate::crt::matherr::testing::quiet_errors(&mut ctx);
            wr_f64(&mut ctx, INFINITY, f64::INFINITY);
            let mut regs = Regs { eax: 0x1234_5600 | kind, ..Regs::default() };
            run(&mut b, addr, &mut regs);
            assert_eq!((b.fpu.top(), b.fpu.st(1).to_f64()), (6, 3.0));
            (regs.eax, b.fpu.st(0).to_f64(), crate::crt::matherr::testing::errno(&mut b.ctx()))
        };
        // AH: the status word's after the test (TOP is 6 in it).
        assert_eq!(log(0x4925ba, 9, 8.0), (0x1234_3000, 3.0, 0));
        assert_eq!(log(0x4925ba, 10, std::f64::consts::E), (0x1234_3000, 1.0, 0));
        assert_eq!(log(0x4925ff, 0, 1000.0), (0x1234_3000, 1000f64.log10(), 0));
        assert_eq!(log(0x4925ff, 0, 0.0).2, 0xe);
        assert_eq!((log(0x4925ff, 0, -1.0).0 & 0xff, log(0x4925ff, 0, f64::NAN).2), (1, 0xd));
        assert_eq!(log(0x4925ba, 8, 0.0).2, 0xd, "kind 8: a domain error even for 0");
    }

    #[test]
    fn parts_of_doubles() {
        const WHOLE: u32 = 0x50_0000;
        let mut b = backend(&[]);
        let mut ctx = b.ctx();
        wr_f64(&mut ctx, 0x0049_58dc, -1.0);
        for x in [2.75, -2.75, 3.0, -3.0, 0.2, -0.2, 0.0, 1e300] {
            let (lo, hi) = halves(x);
            let rest = modf(&mut ctx, lo, hi, WHOLE).to_f64();
            assert_eq!((rd_f64(&ctx, WHOLE), rest), (x.trunc(), x - x.trunc()), "modf {x}");
            assert_eq!(floor(&mut ctx, lo, hi).to_f64(), x.floor(), "floor {x}");
            let m = frexp(&mut ctx, lo, hi, WHOLE).to_f64();
            let e = ctx.rd32(WHOLE) as i32;
            assert!(x == 0.0 || (0.5..1.0).contains(&m.abs()));
            assert_eq!(m * 2f64.powi(e), x, "frexp {x}");
        }
    }

    /// The game's arithmetic must not call the host's transcendental functions: their last bits differ between
    /// platforms (glibc's `atan2` is not even correctly rounded). Checks the code before the tests of each file,
    /// in this crate and in `rl-mem`. Method calls (`.sin(`) and `f64::`/`f32::` paths, so that the own free
    /// functions (`rl_mem::x87::ln`, `atan2`) are not seen; `exp` as a path only (`F80::exp` is the exponent field).
    #[test]
    fn no_host_transcendental_calls_in_the_ported_math() {
        const NAMES: [&str; 26] = [
            "atan2", "atan", "asin", "acos", "sin", "cos", "tan", "sin_cos", "sinh", "cosh", "tanh", "asinh", "acosh",
            "atanh", "ln", "ln_1p", "log", "log10", "log2", "exp2", "exp_m1", "powf", "powi", "cbrt", "hypot", "gamma",
        ];
        let roots =
            [concat!(env!("CARGO_MANIFEST_DIR"), "/src"), concat!(env!("CARGO_MANIFEST_DIR"), "/../rl-mem/src")];
        let mut files = Vec::new();
        for root in roots {
            let mut todo = vec![std::path::PathBuf::from(root)];
            while let Some(dir) = todo.pop() {
                for entry in std::fs::read_dir(&dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        todo.push(path);
                    } else if path.extension().is_some_and(|e| e == "rs") {
                        files.push(path);
                    }
                }
            }
        }
        assert!(files.len() > 20, "the sources were found");
        let calls: Vec<String> =
            NAMES.iter().flat_map(|n| [format!(".{n}("), format!("f64::{n}("), format!("f32::{n}(")]).collect();
        let calls = [calls, vec!["f64::exp(".into(), "f32::exp(".into()]].concat();
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap();
            for (n, line) in code.lines().enumerate() {
                if calls.iter().any(|c| line.contains(c.as_str())) {
                    panic!("{}:{}: a host transcendental call: {}", path.display(), n + 1, line.trim());
                }
            }
        }
    }
}
