//! Division and the arctangent in software, for the first Pentiums, whose FPU divided some numbers
//! wrongly. The start-up sets bit 0 of `0x49946c` ([`super::x87::SOFT_FPATAN_FLAG`]) on such a
//! CPU: never, then, in practice.
//!
//! The division ([`divide_checked`]) is the FPU's, with both numbers scaled first when the divisor
//! is one of the dangerous ones; [`fdiv`] is every form of the instruction.

use crate::port::{Ctx, F80, Mem, port};
use rl_mem::x87::{Fpu, ONE, Rel};

use super::x87::{hardware_fpatan, joined};

/// For the 4 bits after a divisor's first: are they those of a dangerous one (if ones follow)?
const DANGEROUS: u32 = 0x0049_96bc;
/// What the numbers are multiplied by (floats): 15/16, 17/16 for the least dividends, and 2^63
/// for a denormal divisor.
const SCALE: u32 = 0x0049_96cc;
const SCALE_LEAST: u32 = 0x0049_96d0;
const SCALE_DENORMAL: u32 = 0x0049_96d4;

fn rd_f80(ctx: &Ctx, addr: u32) -> F80 {
    let mut b = [0; 10];
    ctx.rd_bytes(addr, &mut b);
    F80::from_le_bytes(b)
}

fn rd_f32(ctx: &Ctx, addr: u32) -> F80 {
    F80::from_f64(f32::from_bits(ctx.rd32(addr)).into())
}

/// The control word with every exception masked, 64 bits of precision and rounding to nearest.
fn exact(cw: u16) -> u16 {
    (cw | 0x033f) & 0xf3ff
}

/// Is the integer bit (the number's first) clear?
fn unnormal(v: F80) -> bool {
    v.mant >> 63 == 0
}

fn exponent(v: F80) -> u16 {
    v.se & 0x7fff
}

/// Guest `0x492b24`: divides the 80-bit number at ESP+0x10 by the one at ESP+4, the result in
/// ST(0). The caller leaves room for two more dwords at ESP+0x1c, and takes it all off the stack.
#[port(0x492b24, abi = "", check = 0x4931_9ab1, clobbers = "eax, eflags")]
pub fn divide_checked(ctx: &mut Ctx) {
    let at = ctx.sp().wrapping_add(4);
    let n = rd_f80(ctx, at + 0xc);
    let mut d = rd_f80(ctx, at);
    let mut f = ctx.fpu();
    f.push(n);
    f.push(d);
    // The scaled divisor, in memory, is the one looked at; the one on the stack stays.
    while unnormal(d) && d.mant != 0 && exponent(d) == 0 {
        let cw = f.cw;
        f.cw = exact(cw);
        ctx.wr16(at + 0x18, cw);
        ctx.wr32(at + 0x1c, f.cw.into());
        let scaled = match exponent(n) {
            0 => unnormal(n),
            0x7fff => false,
            _ => !unnormal(n),
        };
        if !scaled {
            f.cw = cw;
            break;
        }
        d = f.st(0).mul(rd_f32(ctx, SCALE_DENORMAL), f.round());
        f.cw = cw;
        ctx.wr_bytes(at, &d.to_le_bytes());
    }
    let dangerous = !unnormal(d)
        && d.mant >> 56 & 7 == 7
        && ctx.rd8(DANGEROUS + (d.mant >> 59 & 0xf) as u32) != 0
        && !matches!(exponent(d), 0 | 0x7fff);
    if dangerous {
        let cw = f.cw;
        f.cw = exact(cw);
        ctx.wr16(at + 0x18, cw);
        ctx.wr32(at + 0x1c, f.cw.into());
        let scale = rd_f32(ctx, if exponent(n) == 1 { SCALE_LEAST } else { SCALE });
        for i in 0..2 {
            f.set_st(i, f.st(i).mul(scale, f.round()));
        }
        f.cw = cw;
    }
    // `fdivp st(1), st`.
    let d = f.pop();
    let n = f.st(0);
    f.divide(0, n, d);
    ctx.set_fpu(&f);
}

/// Pushes `n` / `d` ([`divide_checked`]).
fn divide(ctx: &mut Ctx, f: &mut Fpu, n: F80, d: F80) {
    ctx.set_fpu(f);
    ctx.with_stack(0x2c, |ctx, base| {
        ctx.wr_bytes(base, &d.to_le_bytes());
        ctx.wr_bytes(base + 0xc, &n.to_le_bytes());
        divide_checked(ctx);
    });
    *f = ctx.fpu();
}

/// Guest `0x492c3b`: the division instruction that is number `op` of these, ST(i) being ST(`op` /
/// 8): 0 `fdiv st, st(i)`; 2 `fdivr st, st(i)`; 4 `fdiv st(i), st`; 5 `fdivp st(i), st`; 6 `fdivr
/// st(i), st`; 7 `fdivrp st(i), st`. 1 and 3 are invalid (the original raises an exception).
#[port(0x492c3b, abi = "eax=op:u32", check = 0x2010_0d16, clobbers = "eax, eflags")]
pub fn fdiv(ctx: &mut Ctx, op: u32) {
    let (i, op) = ((op >> 3) as usize & 7, op & 7);
    if matches!(op, 1 | 3) {
        ctx.call(0x0049_2c4e, Default::default(), &[]);
        return;
    }
    let mut f = ctx.fpu();
    let (a, b) = (f.st(0), f.st(i));
    if i == 0 {
        // Of ST(0) by itself: the FPU's own.
        f.divide(0, a, a);
        if matches!(op, 5 | 7) {
            f.pop();
        }
        ctx.set_fpu(&f);
        return;
    }
    let (n, d) = if matches!(op, 0 | 6 | 7) { (a, b) } else { (b, a) };
    // The operands come off the stack; what stays of them goes back after the division.
    f.pop();
    divide_at(ctx, &mut f, i, n, d);
    match op {
        0 | 2 => {
            let q = f.st(i - 1);
            f.set_st(i - 1, b);
            f.push(q);
        }
        4 | 6 => f.push(a),
        _ => {}
    }
    ctx.set_fpu(&f);
}

/// Replaces ST(`i` - 1) with `n` / `d`.
fn divide_at(ctx: &mut Ctx, f: &mut Fpu, i: usize, n: F80, d: F80) {
    f.xch(i - 1);
    f.pop();
    divide(ctx, f, n, d);
    f.xch(i - 1);
}

/// Guest `0x4930d7`: `fdivp st(1), st`: pops the divisor and replaces ST(1).
#[port(0x4930d7, abi = "", check = 0xf8f7_41cc, clobbers = "eax, eflags")]
pub fn fdivp(ctx: &mut Ctx) {
    let mut f = ctx.fpu();
    let d = f.pop();
    let n = f.pop();
    divide(ctx, &mut f, n, d);
}

/// Guest `0x49315c`: divides ST(0) by the double `lo`, `hi`.
#[port(0x49315c, frame = 0x4, abi = "stack0=lo:u32, stack1=hi:u32", pop = 8, check = 0x3652_6b8f, clobbers = "eflags")]
pub fn fdiv_f64(ctx: &mut Ctx, lo: u32, hi: u32) {
    let d = F80::from_f64(joined(lo, hi));
    let mut f = ctx.fpu();
    if hi & 0x7ff0_0000 == 0x7ff0_0000 {
        let n = f.st(0);
        f.divide(0, n, d);
        ctx.set_fpu(&f);
    } else if f.top() != 0 {
        f.push(d);
        ctx.set_fpu(&f);
        fdivp(ctx);
    } else {
        // The stack may be full: ST(1) makes room meanwhile.
        f.xch(1);
        let below = f.pop();
        f.push(d);
        ctx.set_fpu(&f);
        ctx.with_stack(0x10, |ctx, _| fdivp(ctx));
        let mut f = ctx.fpu();
        f.push(below);
        f.xch(1);
        ctx.set_fpu(&f);
    }
}

/// The polynomial's coefficients (80-bit), the constants pi and pi/2, and the arctangents of 0,
/// 1/16 .. 1.
const COEFFICIENTS: u32 = 0x0049_9570;
const PI: u32 = 0x0049_9554;
const HALF_PI: u32 = 0x0049_955e;
const ARCTANGENTS: u32 = 0x0049_95ac;
const SIXTEEN: u32 = 0x0049_9568;
const SIXTEENTH: u32 = 0x0049_956c;

/// Guest `0x492240`: the arctangent of ST(1) / ST(0), both popped, with [`fdiv`]'s divisions. The
/// FPU's own for zeros, denormals, infinities and NaNs.
#[port(0x492240, frame = 0x30, abi = "", check = 0xae04_8afe, clobbers = "eflags")]
pub fn soft_atan(ctx: &mut Ctx) {
    let mut f = ctx.fpu();
    let x = f.pop();
    let y = f.pop();
    if [x, y].iter().any(|v| unnormal(*v) || matches!(exponent(*v), 0 | 0x7fff)) {
        let v = hardware_fpatan(y, x, f.round().mode);
        f.push(v);
        ctx.set_fpu(&f);
        return;
    }
    let cw = f.cw;
    f.cw = exact(cw);
    // The smaller by the larger, so that the arctangent is of 1 at most.
    let (ax, ay) = (x.abs(), y.abs());
    let rel = ay.compare(ax);
    f.set_cc(rel.cc());
    let swapped = rel != Rel::Less;
    let (small, large) = if swapped { (ax, ay) } else { (ay, ax) };
    // `fdivrp st(1), st` through [`fdiv`] (number 0xf).
    let quotient = |ctx: &mut Ctx, f: &mut Fpu, n: F80, d: F80| {
        f.push(d);
        f.push(n);
        ctx.set_fpu(f);
        ctx.with_stack(0x34, |ctx, _| fdiv(ctx, 0xf));
        *f = ctx.fpu();
        f.pop()
    };
    let q = quotient(ctx, &mut f, small, large);
    let r = f.round();
    // t = i / 16, the nearest to q: atan q = atan t + atan (q - t) / (1 + q t).
    let i = q.mul(rd_f32(ctx, SIXTEEN), r).to_i32(r.mode);
    let t = F80::from_f64(i.into()).mul(rd_f32(ctx, SIXTEENTH), r);
    let (n, d) = (q.sub(t, r), q.mul(t, r).add(ONE, r));
    let v = quotient(ctx, &mut f, n, d);
    // v + v (c0 v^2 + c1 v^4 + c2 v^6 + c3 v^8 + c4 v^10 + c5 v^12), in the original's order.
    let c: [F80; 6] = std::array::from_fn(|k| rd_f80(ctx, COEFFICIENTS + 10 * k as u32));
    let mul = |a: F80, b: F80| a.mul(b, r);
    let add = |a: F80, b: F80| a.add(b, r);
    let v2 = mul(v, v);
    let v4 = mul(v2, v2);
    let v8 = mul(v4, v4);
    let even = add(mul(v4, c[1]), add(mul(v8, c[3]), mul(mul(c[5], v8), v4)));
    let odd = add(mul(mul(c[4], v8), v2), mul(mul(c[2], v4), v2));
    let k = add(add(mul(v2, c[0]), odd), even);
    let table = rd_f80(ctx, ARCTANGENTS.wrapping_add((i as u32) << 4));
    let a = add(add(v, mul(k, v)), table);
    // To the quadrant.
    let negative = |v: F80| v.se & 0x8000 != 0;
    let a = match (swapped, negative(x)) {
        (false, false) => a,
        (false, true) => rd_f80(ctx, PI).sub(a, r),
        (true, false) => rd_f80(ctx, HALF_PI).sub(a, r),
        (true, true) => add(a, rd_f80(ctx, HALF_PI)),
    };
    f.push(if negative(y) { a.negated() } else { a });
    f.cw = cw;
    ctx.set_fpu(&f);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    const CW: u16 = 0x127f;

    fn f(v: f64) -> F80 {
        F80::from_f64(v)
    }

    fn backend(st: &[F80]) -> FlatBackend {
        let mut b = FlatBackend::default();
        for (at, v) in [(SCALE, 0.9375f32), (SCALE_LEAST, 1.0625), (SCALE_DENORMAL, 2f32.powi(63)), (SIXTEEN, 16.0)] {
            b.mem.wr32(at, v.to_bits());
        }
        b.mem.wr32(SIXTEENTH, 0.0625f32.to_bits());
        for k in [1, 4, 7, 10, 13] {
            b.mem.wr8(DANGEROUS + k, 1);
        }
        b.mem.wr_bytes(PI, &f(std::f64::consts::PI).to_le_bytes());
        b.mem.wr_bytes(HALF_PI, &f(std::f64::consts::FRAC_PI_2).to_le_bytes());
        for k in 0..6u32 {
            // The series of the arctangent: -1/3, 1/5, -1/7 ..
            let c = 1.0 / f64::from(2 * k + 3);
            b.mem.wr_bytes(COEFFICIENTS + 10 * k, &f(if k % 2 == 0 { -c } else { c }).to_le_bytes());
        }
        for i in 0..=16u32 {
            b.mem.wr_bytes(ARCTANGENTS + 16 * i, &f((f64::from(i) / 16.0).atan()).to_le_bytes());
        }
        b.fpu = Fpu { cw: CW, ..Fpu::default() };
        for v in st.iter().rev() {
            b.fpu.push(*v);
        }
        b
    }

    /// The numbers the first Pentiums could not divide, and others.
    const DIVISORS: [f64; 6] = [3145727.0, -3145727.0, 9437183.0, 3.0, 0.1, 1e300];

    #[test]
    fn every_division_gives_what_the_fpu_gives() {
        let (n, r) = (4195835.0, 3.5);
        for d in DIVISORS {
            for op in [0x10, 0x12, 0x14, 0x15, 0x16, 0x17] {
                let mut b = backend(&[f(n), f(r), f(d), f(7.0)]);
                fdiv(&mut b.ctx(), op);
                let st: Vec<f64> = (0..4).map(|i| b.fpu.st(i).to_f64()).collect();
                let want = match op & 7 {
                    0 => [n / d, r, d, 7.0],
                    2 => [d / n, r, d, 7.0],
                    4 => [n, r, d / n, 7.0],
                    5 => [r, d / n, 7.0, 0.0],
                    6 => [n, r, n / d, 7.0],
                    _ => [r, n / d, 7.0, 0.0],
                };
                let popped = usize::from(op & 1 != 0);
                assert_eq!((st[..3 + 1 - popped].to_vec(), b.fpu.top()), (want[..4 - popped].to_vec(), 4 + popped));
                assert_eq!(b.fpu.cw, CW);
            }
            let mut b = backend(&[f(n), f(2.0)]);
            let (lo, hi) = super::super::x87::halves(d);
            fdiv_f64(&mut b.ctx(), lo, hi);
            assert_eq!((b.fpu.st(0).to_f64(), b.fpu.st(1).to_f64(), b.fpu.top()), (n / d, 2.0, 6));
        }
        // A number by itself.
        for (op, top) in [(0, 7), (2, 7), (4, 7), (5, 0), (6, 7), (7, 0)] {
            let mut b = backend(&[f(5.0)]);
            fdiv(&mut b.ctx(), op);
            assert_eq!((b.fpu.regs[7].to_f64(), b.fpu.top()), (1.0, top));
        }
        // With a full stack, TOP is 0.
        let mut b = backend(&[6.0, 1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 8.0].map(f));
        let (lo, hi) = super::super::x87::halves(2.0);
        fdiv_f64(&mut b.ctx(), lo, hi);
        let st: Vec<f64> = (0..8).map(|i| b.fpu.st(i).to_f64()).collect();
        assert_eq!(st, [3.0, 1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 8.0]);
    }

    #[test]
    fn special_divisors() {
        // An infinity, and a denormal 80-bit number by itself and by a normal one.
        let mut b = backend(&[f(5.0)]);
        let (lo, hi) = super::super::x87::halves(f64::INFINITY);
        fdiv_f64(&mut b.ctx(), lo, hi);
        assert_eq!(b.fpu.st(0), f(0.0));
        let tiny = F80 { mant: 1 << 40, se: 0 };
        for n in [tiny, F80 { mant: 1 << 63, se: 1 }, f(1.0)] {
            let mut b = backend(&[tiny, n]);
            fdivp(&mut b.ctx());
            assert_eq!(b.fpu.st(0), n.div(tiny, Fpu { cw: CW, ..Fpu::default() }.round()));
        }
        // By zero.
        let mut b = backend(&[f(0.0), f(-1.0)]);
        fdivp(&mut b.ctx());
        assert_eq!((b.fpu.st(0).to_f64(), b.fpu.sw & 0x3f), (f64::NEG_INFINITY, 4));
    }

    #[test]
    fn the_arctangent_in_every_quadrant() {
        for x in [1.0, -1.0, 0.03, -5.0, 1e200, -1e-200] {
            for y in [1.0, -1.0, 0.7, -0.01, 12.0] {
                let mut b = backend(&[f(x), f(y)]);
                soft_atan(&mut b.ctx());
                let (got, want) = (b.fpu.st(0).to_f64(), rl_mem::x87::atan2(y, x));
                assert!((got - want).abs() <= want.abs() * 1e-15, "{y} / {x}: {got}, not {want}");
                assert_eq!((b.fpu.cw, b.fpu.top()), (CW, 7));
            }
        }
        let mut b = backend(&[f(-1.0), f(0.0)]);
        soft_atan(&mut b.ctx());
        assert_eq!(b.fpu.st(0).to_f64(), std::f64::consts::PI);
    }
}
