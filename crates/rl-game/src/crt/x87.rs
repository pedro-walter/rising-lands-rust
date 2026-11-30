//! x87 helpers of the math library: `acos` and the pieces it is built from. Their arguments and
//! results are on the FPU stack; the arithmetic is [`rl_mem::x87`]'s, rounded under the guest's
//! control word (the game runs with `0x127f`: 53-bit precision, round to nearest).

use crate::port::{Ctx, F80, Mem, Regs, port};
use rl_mem::x87::{ONE, ZERO, cc};

/// Bit 0 set: `fpatan` is done in software ([`soft_fpatan`]) instead of by the FPU. Clear in
/// every scenario.
pub const SOFT_FPATAN_FLAG: u32 = 0x0049_946c;
/// pi/2 as an 80-bit constant (the double value, low significand bits zero).
pub const HALF_PI: u32 = 0x0049_9048;
/// Software arctangent of ST(1)/ST(0) (not ported: reached only with [`SOFT_FPATAN_FLAG`] set).
const SOFT_ATAN: u32 = 0x0049_2240;
/// Math-error dispatch (`matherr` and errno; error code, retires at P4).
const MATH_ERROR: u32 = 0x0049_2440;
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
    let eax = ctx.with_stack(4, |ctx, _| sqrt_checked(ctx, (ax & !0xff) | DOMAIN as u32));
    if eax as u8 == 0 {
        // Stack: root, x. atan2(x, root), then pi/2 minus it.
        let mut f = ctx.fpu();
        f.xch(1);
        let (y, root) = (f.pop(), f.pop());
        ctx.set_fpu(&f);
        let a = ctx.with_stack(4, |ctx, _| fpatan(ctx, y, root));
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
    x.round_to_int(rl_mem::x87::Mode::Zero)
}

/// Guest `0x48fee7`: arctangent of ST(0)/ST(1) (`fpatan` after an exchange), both popped, the
/// result pushed. The FPU does it as Unicorn does, with the host's double `atan2` on the two
/// values rounded to double; with [`SOFT_FPATAN_FLAG`] bit 0 set, [`soft_fpatan`] does it.
#[port(0x48fee7, abi = "st0=y:F80, st1=x:F80 -> st0", check = 0xb069_891b, clobbers = "eflags")]
pub fn fpatan(ctx: &mut Ctx, y: F80, x: F80) -> F80 {
    if ctx.rd8(SOFT_FPATAN_FLAG) & 1 == 0 {
        let mode = ctx.fpu().round().mode;
        return F80::from_f64(y.to_f64_mode(mode).atan2(x.to_f64_mode(mode)));
    }
    // ST(0) = x, ST(1) = y after the exchange, as the software version expects them.
    let mut f = ctx.fpu();
    f.push(y);
    f.push(x);
    ctx.set_fpu(&f);
    ctx.with_stack(4, |ctx, _| soft_fpatan(ctx));
    let mut f = ctx.fpu();
    let v = f.pop();
    ctx.set_fpu(&f);
    v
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
        rel == rl_mem::x87::Rel::Greater
    };
    let code = match kind {
        1..=3 => Some(0x2040 | kind as u32),
        4 if negative(ctx) => None,
        _ if kind == 6 && negative(ctx) => Some(0x1100 | kind as u32),
        _ => Some(0x8100 | kind as u32),
    };
    let result = match code {
        Some(code) => {
            ctx.with_stack(0x18, |ctx, _| {
                ctx.call(MATH_ERROR, Regs { eax: code, edx: arg_addr, ..Regs::default() }, &[]);
            });
            let mut f = ctx.fpu();
            let v = f.pop().to_f64_mode(f.round().mode);
            ctx.set_fpu(&f);
            v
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
    ctx.with_stack(0x7a, |ctx, _| ctx.call(SOFT_ATAN, Regs::default(), &[]));
    let after = ctx.fpu();
    saved.set_st(0, after.st(0));
    saved.sw |= after.sw & 0xff;
    ctx.set_fpu(&saved);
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
            let want = std::f64::consts::FRAC_PI_2 - x.atan2((1.0 - x * x).sqrt());
            assert_eq!(b.fpu.st(0).to_f64(), want, "acos {x}");
            assert_eq!((b.fpu.top(), b.fpu.st(1).to_f64()), (6, 7.0), "the stack below is kept");
            assert_eq!(regs.eax & 0xffff_00ff, 0x1234_0000);
        }
    }

    #[test]
    fn acos_out_of_domain_raises_the_math_error() {
        // The math error runs guest code, which a FlatBackend refuses.
        let mut b = backend(&[2.0]);
        let mut regs = Regs::default();
        let mut ctx = b.ctx();
        regs.esp = ctx.sp();
        (find(0x48d5ce).unwrap().call)(&mut ctx, &mut regs);
        assert_eq!(ctx.failed(), Some("no guest code in a FlatBackend (0x492440)"));
        assert_eq!(regs.eax & 0xff, 1);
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
        let mut regs = Regs { eax: 3, ..Regs::default() };
        run(&mut b, 0x48ff4a, &mut regs);
        assert_eq!((regs.eax & 0xff, b.fpu.st(0).to_f64()), (1, 5.0));
    }

    #[test]
    fn fpatan_in_hardware_and_in_software() {
        let mut b = backend(&[1.0, -1.0]);
        run(&mut b, 0x48fee7, &mut Regs::default());
        assert_eq!((b.fpu.top(), b.fpu.st(0).to_f64()), (7, 1.0f64.atan2(-1.0)));
        // The software path saves the FPU and calls guest code.
        let mut b = backend(&[1.0, 2.0]);
        b.mem.wr8(SOFT_FPATAN_FLAG, 1);
        let mut ctx = b.ctx();
        let mut regs = Regs { esp: ctx.sp(), ..Regs::default() };
        (find(0x48fee7).unwrap().call)(&mut ctx, &mut regs);
        assert_eq!(ctx.failed(), Some("no guest code in a FlatBackend (0x492240)"));
        let f = ctx.fpu();
        assert_eq!((f.cw, f.top(), f.st(0).to_f64()), (CW, 7, 2.0), "restored, y in place of the result");
    }

    #[test]
    fn math_error_codes() {
        // Kind 4 with a negative argument pushes +0 itself; the others call the guest dispatch
        // (which fails here, so nothing is pushed for them: their result replaces ST(0)).
        for (kind, arg) in [(4u8, -2.0f64), (4, 2.0), (6, -2.0), (6, 2.0), (1, 0.5), (0, 1.0)] {
            let mut b = backend(&[9.0]);
            let mut ctx = b.ctx();
            let sp = ctx.sp();
            ctx.wr32(sp + 4, arg.to_bits() as u32);
            ctx.wr32(sp + 8, (arg.to_bits() >> 32) as u32);
            ctx.wr32(sp + 12, kind as u32);
            let mut regs = Regs { esp: sp, eax: 0x55, ..Regs::default() };
            (find(0x4914c8).unwrap().call)(&mut ctx, &mut regs);
            let f = ctx.fpu();
            let pushed = kind == 4 && arg < 0.0;
            assert_eq!(f.top(), if pushed { 6 } else { 7 }, "kind {kind}");
            if pushed {
                assert!(ctx.failed().is_none());
                assert_eq!(f.st(0), ZERO);
                assert_eq!(f.sw & 0x4500, 0, "0 > arg: no condition code set");
            } else {
                assert_eq!(ctx.failed(), Some("no guest code in a FlatBackend (0x492440)"));
            }
            assert_eq!(regs.eax, 0x55);
        }
        assert_eq!(find(0x4914c8).unwrap().pop, 12);
        assert_eq!(Round::from_cw(CW).bits, 53);
    }
}
