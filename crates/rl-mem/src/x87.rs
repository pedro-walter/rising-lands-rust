//! The x87 FPU as the reference machine (Unicorn 2.1.5, QEMU 5 softfloat) runs it: the register
//! stack ([`Fpu`]) and the extended-precision arithmetic of the helpers the game uses.
//!
//! * Results are rounded once, to the precision and rounding mode of the control word ([`Round`]):
//!   PC 0 = 24 bits, 2 = 53 bits, 1 and 3 = 64 bits, always with the 15-bit exponent range. A tiny
//!   result is shifted to exponent 0 first and rounded at the same bit position, as softfloat does.
//! * Invalid operations give the x87 default NaN (`0xffff c000000000000000`); a NaN operand
//!   propagates by the x87 rules (the larger significand of two, a signalling one made quiet).
//! * Exception flags are not modelled: Unicorn's x87 does not raise them for these instructions
//!   (QEMU 5 does not copy the softfloat flags into the status word), and neither does this.
//! * The stack has no stack-fault detection either, again as in Unicorn: a push onto a full
//!   register overwrites it, a pop of an empty one just moves TOP.

use crate::x86::F80;

/// The control word after `fninit`.
pub const CW_INIT: u16 = 0x037f;
/// The x87 default (indefinite) NaN.
pub const DEFAULT_NAN: F80 = F80 { mant: 0xc000_0000_0000_0000, se: 0xffff };
/// `fld1`.
pub const ONE: F80 = F80 { mant: 1 << 63, se: 0x3fff };
/// `fldz`.
pub const ZERO: F80 = F80 { mant: 0, se: 0 };

/// Condition-code bits of the status word: C0, C1, C2, C3.
pub mod cc {
    pub const C0: u16 = 0x0100;
    pub const C1: u16 = 0x0200;
    pub const C2: u16 = 0x0400;
    pub const C3: u16 = 0x4000;
}

/// Status word: division by zero.
const ZE: u16 = 0x0004;

/// The FPU state a port can see: control word, status word (TOP in bits 11-13), which physical
/// registers are empty, and the eight physical registers (`regs[i]` is R*i*, ST(*k*) is
/// `regs[(TOP + k) & 7]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fpu {
    pub cw: u16,
    pub sw: u16,
    /// Bit *i* set: R*i* is empty (tag 11).
    pub empty: u8,
    pub regs: [F80; 8],
}

impl Default for Fpu {
    /// The state after `fninit`.
    fn default() -> Fpu {
        Fpu { cw: CW_INIT, sw: 0, empty: 0xff, regs: [F80::default(); 8] }
    }
}

impl Fpu {
    pub fn top(&self) -> usize {
        ((self.sw >> 11) & 7) as usize
    }

    fn set_top(&mut self, t: usize) {
        self.sw = (self.sw & !0x3800) | ((t as u16 & 7) << 11);
    }

    fn phys(&self, i: usize) -> usize {
        (self.top() + i) & 7
    }

    /// ST(`i`).
    pub fn st(&self, i: usize) -> F80 {
        self.regs[self.phys(i)]
    }

    pub fn set_st(&mut self, i: usize, v: F80) {
        let p = self.phys(i);
        self.regs[p] = v;
    }

    /// Is ST(`i`) empty?
    pub fn st_empty(&self, i: usize) -> bool {
        self.empty & (1 << self.phys(i)) != 0
    }

    /// `fld`: TOP down by one, the new ST(0) valid.
    pub fn push(&mut self, v: F80) {
        let t = (self.top() + 7) & 7;
        self.set_top(t);
        self.regs[t] = v;
        self.empty &= !(1 << t);
    }

    /// `fstp`: ST(0) marked empty (its value stays in the register), TOP up by one.
    pub fn pop(&mut self) -> F80 {
        let t = self.top();
        self.empty |= 1 << t;
        self.set_top(t + 1);
        self.regs[t]
    }

    /// `fxch st(i)`.
    pub fn xch(&mut self, i: usize) {
        let (a, b) = (self.phys(0), self.phys(i));
        self.regs.swap(a, b);
    }

    /// Sets C3, C2 and C0 (a compare result, [`Rel::cc`]); C1 is kept, as `fcom` and `ftst` do here.
    pub fn set_cc(&mut self, bits: u16) {
        self.sw = (self.sw & !(cc::C3 | cc::C2 | cc::C0)) | bits;
    }

    /// `fdiv`: ST(`to`) = `a` / `b`; dividing by zero (even zero) sets the status word's flag.
    pub fn divide(&mut self, to: usize, a: F80, b: F80) {
        if b.is_zero() {
            self.sw |= ZE;
            if self.sw & !self.cw & 0x3f != 0 {
                self.sw |= 0x8080; // busy, error summary
            }
        }
        self.set_st(to, a.div(b, self.round()));
    }

    /// Rounding of arithmetic results under the current control word.
    pub fn round(&self) -> Round {
        Round::from_cw(self.cw)
    }

    /// The tag word as `fnstenv` stores it (00 valid, 01 zero, 10 special, 11 empty).
    pub fn tag_word(&self) -> u16 {
        let mut t = 0u16;
        for i in (0..8).rev() {
            t <<= 2;
            let r = self.regs[i];
            let exp = r.se & 0x7fff;
            t |= if self.empty & (1 << i) != 0 {
                3
            } else if exp == 0 && r.mant == 0 {
                1
            } else if exp == 0 || exp == 0x7fff || r.mant >> 63 == 0 {
                2
            } else {
                0
            };
        }
        t
    }

    /// The empty mask of a tag word (only 11 means empty).
    pub fn empty_of_tags(tags: u16) -> u8 {
        (0..8).fold(0, |m, i| m | (u8::from((tags >> (2 * i)) & 3 == 3) << i))
    }
}

/// Rounding direction (control word bits 10-11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Nearest,
    Down,
    Up,
    Zero,
}

/// Rounding mode and significand width of arithmetic results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Round {
    pub mode: Mode,
    /// Significand bits: 24, 53 or 64.
    pub bits: u32,
}

impl Round {
    pub const EXTENDED: Round = Round { mode: Mode::Nearest, bits: 64 };

    pub fn from_cw(cw: u16) -> Round {
        let mode = match (cw >> 10) & 3 {
            0 => Mode::Nearest,
            1 => Mode::Down,
            2 => Mode::Up,
            _ => Mode::Zero,
        };
        let bits = match (cw >> 8) & 3 {
            0 => 24,
            2 => 53,
            _ => 64,
        };
        Round { mode, bits }
    }

    /// Does the dropped part `rest` (of `width` bits, `width` >= 1) round `kept` away from zero?
    fn up(self, neg: bool, kept: u128, rest: u128, width: u32) -> bool {
        if rest == 0 {
            return false;
        }
        match self.mode {
            Mode::Nearest => {
                let half = 1u128 << (width - 1);
                rest > half || (rest == half && kept & 1 == 1)
            }
            Mode::Zero => false,
            Mode::Up => !neg,
            Mode::Down => neg,
        }
    }
}

/// Result of a comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rel {
    Less,
    Equal,
    Greater,
    Unordered,
}

impl Rel {
    /// C3, C2, C0 as `fcom`/`ftst` set them.
    pub fn cc(self) -> u16 {
        match self {
            Rel::Less => cc::C0,
            Rel::Equal => cc::C3,
            Rel::Greater => 0,
            Rel::Unordered => cc::C3 | cc::C2 | cc::C0,
        }
    }
}

/// `v` shifted right by `n`, any bit shifted out ORed into bit 0.
fn jam(v: u128, n: u32) -> u128 {
    match n {
        0 => v,
        1..128 => (v >> n) | u128::from(v << (128 - n) != 0),
        _ => u128::from(v != 0),
    }
}

impl F80 {
    fn neg(self) -> bool {
        self.se & 0x8000 != 0
    }

    fn exp(self) -> i32 {
        (self.se & 0x7fff) as i32
    }

    pub fn is_nan(self) -> bool {
        self.exp() == 0x7fff && self.mant << 1 != 0
    }

    fn is_inf(self) -> bool {
        self.exp() == 0x7fff && self.mant << 1 == 0
    }

    fn is_zero(self) -> bool {
        self.exp() == 0 && self.mant == 0
    }

    /// Unnormals (exponent not 0, integer bit clear): Unicorn treats them as invalid operands.
    fn invalid_encoding(self) -> bool {
        self.mant >> 63 == 0 && self.exp() != 0
    }

    fn inf(neg: bool) -> F80 {
        F80 { mant: 1 << 63, se: 0x7fff | (u16::from(neg) << 15) }
    }

    fn zero(neg: bool) -> F80 {
        F80 { mant: 0, se: u16::from(neg) << 15 }
    }

    /// Significand with the exponent of a normal number: a denormal's exponent 0 counts as 1.
    fn unpacked(self) -> (i32, u64) {
        (self.exp().max(1), self.mant)
    }

    /// The x87 choice between NaN operands (at least one of `a`, `b` is a NaN), made quiet.
    fn pick_nan(a: F80, b: F80) -> F80 {
        let quiet = |x: F80| F80 { mant: x.mant | 1 << 62, se: x.se };
        let snan = |x: F80| x.is_nan() && x.mant & (1 << 62) == 0;
        let a_larger = match a.mant.cmp(&b.mant) {
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Equal => a.se < b.se,
        };
        let take_b = match (a.is_nan(), snan(a), b.is_nan(), snan(b)) {
            (true, true, true, true) => !a_larger,
            (true, true, bn, bs) => bn && !bs,
            (true, false, bn, bs) => !(bs || !bn) && !a_larger,
            _ => true,
        };
        quiet(if take_b { b } else { a })
    }

    /// Rounds `sig` (integer bit at bit 127 when not zero, sticky in bit 0) times
    /// 2^(`exp` - 16383) to `r` and packs it.
    fn round_pack(neg: bool, mut exp: i32, mut sig: u128, r: Round) -> F80 {
        if sig == 0 {
            return F80::zero(neg);
        }
        if exp <= 0 {
            sig = jam(sig, (1 - exp) as u32);
            exp = 0;
        }
        let drop = 128 - r.bits;
        let mut kept = sig >> drop;
        let rest = sig & ((1u128 << drop) - 1);
        if r.up(neg, kept, rest, drop) {
            kept += 1;
            if kept >> r.bits != 0 {
                kept >>= 1;
                exp += 1;
            } else if exp == 0 && kept >> (r.bits - 1) != 0 {
                exp = 1;
            }
        }
        if exp >= 0x7fff {
            let to_max = match r.mode {
                Mode::Zero => true,
                Mode::Up => neg,
                Mode::Down => !neg,
                Mode::Nearest => false,
            };
            if to_max {
                let mant = !0u64 << (64 - r.bits);
                return F80 { mant, se: 0x7ffe | (u16::from(neg) << 15) };
            }
            return F80::inf(neg);
        }
        let mant = (kept << (64 - r.bits)) as u64;
        F80 { mant, se: (if mant == 0 { 0 } else { exp as u16 }) | (u16::from(neg) << 15) }
    }

    /// Normalises `sig` (not zero) so that bit 127 is set, then rounds.
    fn norm_round(neg: bool, exp: i32, sig: u128, r: Round) -> F80 {
        let lz = sig.leading_zeros();
        F80::round_pack(neg, exp - lz as i32, sig << lz, r)
    }

    /// `fadd`: `self + b`.
    pub fn add(self, b: F80, r: Round) -> F80 {
        self.add_signed(b, b.neg(), r)
    }

    /// `fsub`: `self - b`.
    pub fn sub(self, b: F80, r: Round) -> F80 {
        self.add_signed(b, !b.neg(), r)
    }

    /// `self` plus `b` with its sign replaced by `b_neg`.
    fn add_signed(self, b: F80, b_neg: bool, r: Round) -> F80 {
        let a = self;
        if a.invalid_encoding() || b.invalid_encoding() {
            return DEFAULT_NAN;
        }
        if a.is_nan() || b.is_nan() {
            return F80::pick_nan(a, b);
        }
        let (an, bn) = (a.neg(), b_neg);
        match (a.is_inf(), b.is_inf()) {
            (true, true) if an != bn => return DEFAULT_NAN,
            (true, _) => return a,
            (false, true) => return F80::inf(bn),
            _ => {}
        }
        if a.is_zero() && b.is_zero() {
            // Same signs keep it; opposite signs give +0, or -0 when rounding down.
            return F80::zero(if an == bn { an } else { r.mode == Mode::Down });
        }
        let (ae, am) = a.unpacked();
        let (be, bm) = b.unpacked();
        // Both significands with 63 bits of headroom below; the smaller one aligned with jamming.
        let (big_e, big, small, big_neg, small_neg) = if (ae, am) >= (be, bm) {
            (ae, (am as u128) << 63, jam((bm as u128) << 63, (ae - be) as u32), an, bn)
        } else {
            (be, (bm as u128) << 63, jam((am as u128) << 63, (be - ae) as u32), bn, an)
        };
        let (sig, neg) = if big_neg == small_neg {
            (big + small, big_neg)
        } else {
            if big == small {
                return F80::zero(r.mode == Mode::Down);
            }
            (big - small, big_neg)
        };
        // Bit 126 is the integer bit of `big`: the sum's top bit is at most 127.
        F80::norm_round(neg, big_e + 1, sig, r)
    }

    /// `fmul`: `self * b`.
    pub fn mul(self, b: F80, r: Round) -> F80 {
        let a = self;
        if a.invalid_encoding() || b.invalid_encoding() {
            return DEFAULT_NAN;
        }
        if a.is_nan() || b.is_nan() {
            return F80::pick_nan(a, b);
        }
        let neg = a.neg() != b.neg();
        if a.is_inf() || b.is_inf() {
            if a.is_zero() || b.is_zero() {
                return DEFAULT_NAN;
            }
            return F80::inf(neg);
        }
        if a.mant == 0 || b.mant == 0 {
            return F80::zero(neg);
        }
        let (ae, am) = a.unpacked();
        let (be, bm) = b.unpacked();
        let sig = am as u128 * bm as u128;
        // Two integer bits at 126 make one at 127 after `norm_round`'s shift by one.
        F80::norm_round(neg, ae + be - 16383 + 1, sig, r)
    }

    /// `fdiv`: `self / b`.
    pub fn div(self, b: F80, r: Round) -> F80 {
        let a = self;
        if a.invalid_encoding() || b.invalid_encoding() {
            return DEFAULT_NAN;
        }
        if a.is_nan() || b.is_nan() {
            return F80::pick_nan(a, b);
        }
        let neg = a.neg() != b.neg();
        match (a.is_inf(), b.is_inf()) {
            (true, true) => return DEFAULT_NAN,
            (true, _) => return F80::inf(neg),
            (_, true) => return F80::zero(neg),
            _ => {}
        }
        match (a.mant, b.mant) {
            (0, 0) => return DEFAULT_NAN,
            (0, _) => return F80::zero(neg),
            (_, 0) => return F80::inf(neg),
            _ => {}
        }
        let normal = |x: F80| {
            let (e, m) = x.unpacked();
            let lz = m.leading_zeros();
            (e - lz as i32, u128::from(m << lz))
        };
        let ((ae, am), (be, bm)) = (normal(a), normal(b));
        // 127 bits of quotient after the point, the last one sticky.
        let (high, rest) = ((am << 63) / bm, (am << 63) % bm);
        let (low, rest) = ((rest << 64) / bm, (rest << 64) % bm);
        F80::norm_round(neg, ae - be + 16383, (high << 64) | low | u128::from(rest != 0), r)
    }

    /// `fabs`.
    pub fn abs(self) -> F80 {
        F80 { se: self.se & 0x7fff, ..self }
    }

    /// `fchs`.
    pub fn negated(self) -> F80 {
        F80 { se: self.se ^ 0x8000, ..self }
    }

    /// `fistp dword` under rounding mode `mode`: what does not fit gives `0x80000000`.
    pub fn to_i32(self, mode: Mode) -> i32 {
        let v = self.round_to_int(mode).to_f64();
        if (-2147483648.0..2147483648.0).contains(&v) { v as i32 } else { i32::MIN }
    }

    /// `fyl2x`: `y` times the binary logarithm of `self`, `None` when that is not above 0 (the
    /// instruction then does nothing but set C2). Like the reference machine, on both values
    /// rounded to double (in `mode`) and with natural logarithms; the logarithm is [`ln`]'s.
    pub fn log2_times(self, y: F80, mode: Mode) -> Option<F80> {
        let x = self.to_f64_mode(mode);
        (x > 0.0).then(|| F80::from_f64(ln(x) / std::f64::consts::LN_2 * y.to_f64_mode(mode)))
    }

    /// `fsqrt`.
    pub fn sqrt(self, r: Round) -> F80 {
        let a = self;
        if a.invalid_encoding() {
            return DEFAULT_NAN;
        }
        if a.is_nan() {
            return F80::pick_nan(a, a);
        }
        if a.is_zero() {
            return a;
        }
        if a.neg() {
            return DEFAULT_NAN;
        }
        if a.is_inf() {
            return a;
        }
        // Normalise a denormal: value = m * 2^(e - 16383 - 63), m in [2^63, 2^64).
        let (mut e, mut m) = a.unpacked();
        let lz = m.leading_zeros();
        m <<= lz;
        e -= lz as i32;
        let u = e - 16383;
        // n = m * 2^63 (or 2^64 for an odd exponent), so isqrt(n) is the 64-bit root.
        let n = (m as u128) << (63 + (u & 1) as u32);
        let root = n.isqrt();
        let rem = n - root * root;
        // The next bit is set when (root + 1/2)^2 <= n, that is when rem > root.
        let sig = (root << 64) | (u128::from(rem > root) << 63) | u128::from(rem != 0);
        F80::round_pack(false, (u >> 1) + 16383, sig, r)
    }

    /// `fcom` / `ftst` (with `b` = 0).
    pub fn compare(self, b: F80) -> Rel {
        let a = self;
        if a.invalid_encoding() || b.invalid_encoding() || a.is_nan() || b.is_nan() {
            return Rel::Unordered;
        }
        if a.is_zero() && b.is_zero() {
            return Rel::Equal;
        }
        let key = |x: F80| {
            let mag = ((x.exp() as i128) << 64) | x.mant as i128;
            if x.neg() { -mag } else { mag }
        };
        match key(a).cmp(&key(b)) {
            std::cmp::Ordering::Less => Rel::Less,
            std::cmp::Ordering::Equal => Rel::Equal,
            std::cmp::Ordering::Greater => Rel::Greater,
        }
    }

    /// `frndint` under rounding mode `mode` (the precision control does not apply).
    pub fn round_to_int(self, mode: Mode) -> F80 {
        let a = self;
        if a.invalid_encoding() {
            return DEFAULT_NAN;
        }
        let e = a.exp();
        if e >= 0x403e {
            return if a.is_nan() { F80::pick_nan(a, a) } else { a };
        }
        let neg = a.neg();
        if e < 0x3fff {
            if e == 0 && a.mant << 1 == 0 {
                return a;
            }
            let one = F80 { mant: 1 << 63, se: 0x3fff | (u16::from(neg) << 15) };
            return match mode {
                Mode::Nearest if e == 0x3ffe && a.mant << 1 != 0 => one,
                Mode::Down if neg => one,
                Mode::Up if !neg => one,
                _ => F80::zero(neg),
            };
        }
        let last = 1u64 << (0x403e - e);
        let rest = last - 1;
        let mut m = a.mant as u128;
        let up =
            Round { mode, bits: 64 }.up(neg, (a.mant & last != 0) as u128, (a.mant & rest) as u128, 0x403e - e as u32);
        m &= !(rest as u128);
        if up {
            m += last as u128;
        }
        if m >> 64 != 0 {
            return F80 { mant: 1 << 63, se: a.se + 1 };
        }
        F80 { mant: m as u64, se: a.se }
    }

    /// `fst qword` under rounding mode `mode` (the precision control does not apply).
    pub fn to_f64_mode(self, mode: Mode) -> f64 {
        if self.invalid_encoding() {
            return f64::from_bits(0xfff8_0000_0000_0000);
        }
        if self.exp() == 0x7fff || self.mant == 0 {
            return self.to_f64();
        }
        let neg = self.neg();
        let sign = u64::from(neg) << 63;
        let (e, m) = self.unpacked();
        let lz = m.leading_zeros();
        let m = m << lz;
        // Unbiased exponent of the integer bit, then the bits a double keeps.
        let u = e - 16383 - lz as i32;
        let drop = if u >= -1022 { 11 } else { 11 + (-1022 - u) as u32 };
        let r = Round { mode, bits: 53 };
        let m = m as u128;
        let (mut kept, rest) = if drop >= 128 { (0, m) } else { (m >> drop, m & ((1u128 << drop) - 1)) };
        if r.up(neg, kept, rest, drop.min(127)) {
            kept += 1;
        }
        if u < -1022 {
            // Subnormal; a carry into bit 52 makes the smallest normal, which the layout encodes.
            return f64::from_bits(sign | kept as u64);
        }
        let mut be = u + 1023;
        if kept >> 53 != 0 {
            kept >>= 1;
            be += 1;
        }
        if be >= 0x7ff {
            let to_max = matches!((mode, neg), (Mode::Zero, _) | (Mode::Up, true) | (Mode::Down, false));
            return f64::from_bits(sign | if to_max { 0x7fef_ffff_ffff_ffff } else { 0x7ff0_0000_0000_0000 });
        }
        f64::from_bits(sign | (be as u64) << 52 | (kept as u64 & ((1 << 52) - 1)))
    }
}

/// Fraction bits of [`ln`]'s fixed-point numbers.
const LN_BITS: u32 = 116;

/// The natural logarithm of `x` (above 0), to the nearest double: the same on every host, which
/// the host's own need not be.
pub fn ln(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    // x = m / 2^52 * 2^e, m / 2^52 from 1 to 2.
    let (mut e, mut m) = ((x.to_bits() >> 52) as i32 - 1023, x.to_bits() & ((1 << 52) - 1));
    if e == -1023 {
        let shift = m.leading_zeros() - 11;
        m <<= shift;
        e = -1022 - shift as i32;
    } else {
        m |= 1 << 52;
    }
    // Nearer to 1: from 1/sqrt(2) to sqrt(2). m / one is the number.
    let mut one = 1u64 << 52;
    if m > 0x16_a09e_667f_3bcc {
        one <<= 1;
        e += 1;
    }
    // ln m = 2 atanh t = 2 (t + t^3/3 + t^5/5 ...), t = (m - 1) / (m + 1). When it is the whole
    // result (e = 0), t is taken 2^up times larger, so that a small one has as many digits.
    let n = m.abs_diff(one);
    if e == 0 && n == 0 {
        return 0.0;
    }
    let up = if e == 0 { n.leading_zeros() - 11 } else { 0 };
    let (n, d) = (u128::from(n << up) << 70, u128::from(m + one));
    let t = ((n / d) << (LN_BITS - 70)) | (((n % d) << (LN_BITS - 70)) / d);
    let t2 = mul_fixed(t, t, LN_BITS) >> (2 * up);
    let (mut power, mut sum, mut k) = (t, t, 1);
    while power != 0 {
        power = mul_fixed(power, t2, LN_BITS);
        k += 2;
        sum += power / k;
    }
    // ln 2 = 2 atanh 1/3.
    let (mut power, mut ln2, mut k) = ((2u128 << LN_BITS) / 3, 0u128, 1);
    while power != 0 {
        ln2 += power / k;
        power /= 9;
        k += 2;
    }
    let small = if m < one { -2 * sum as i128 } else { 2 * sum as i128 };
    let total = i128::from(e) * ln2 as i128 + small;
    // To the nearest double, ties to even (which do not happen).
    let v = total.unsigned_abs();
    let drop = 128 - 53 - v.leading_zeros() as i32;
    let (mut kept, rest) = match drop {
        ..=0 => (v << -drop, 0),
        _ => (v >> drop, v << (128 - drop)),
    };
    if rest > 1 << 127 || (rest == 1 << 127 && kept & 1 == 1) {
        kept += 1;
    }
    let scale = f64::from_bits(((1023 + drop - (LN_BITS + up) as i32) as u64) << 52);
    let r = kept as u64 as f64 * scale;
    if total < 0 { -r } else { r }
}

/// The product of two fixed-point numbers below 2 with `bits` (64 to 127) fraction bits, rounded down.
fn mul_fixed(a: u128, b: u128, bits: u32) -> u128 {
    let low = |x: u128| x & u128::from(u64::MAX);
    let (ah, al, bh, bl) = (a >> 64, low(a), b >> 64, low(b));
    let cross = ((al * bl) >> 64) + low(ah * bl) + low(al * bh);
    let high = ah * bh + ((ah * bl) >> 64) + ((al * bh) >> 64) + (cross >> 64);
    // `high` is the product from bit 128 up, `cross` the 64 bits below.
    (high << (128 - bits)) | (low(cross) >> (bits - 64))
}

/// Fraction bits of [`atan2`]'s fixed-point angles.
const ATAN_BITS: u32 = 120;
/// pi (rounded down) with [`ATAN_BITS`] fraction bits.
const PI: u128 = 0x0324_3f6a_8885_a308_d313_198a_2e03_7073;

/// `floor(a * 2^s / b)` for `s >= 0` and a quotient that fits; for `s < 0`, `floor(a / b / 2^-s)`.
fn scaled_div(a: u128, b: u128, s: i32) -> u128 {
    let (mut q, mut r) = (a / b, a % b);
    if s < 0 {
        return q.checked_shr(s.unsigned_abs()).unwrap_or(0);
    }
    for _ in 0..s {
        r <<= 1;
        q <<= 1;
        if r >= b {
            r -= b;
            q |= 1;
        }
    }
    q
}

/// `atan(s)` for `0 <= s <= 1/2`, with [`ATAN_BITS`] fraction bits: the alternating series.
fn atan_series(s: u128) -> u128 {
    let s2 = mul_fixed(s, s, ATAN_BITS);
    let (mut power, mut sum, mut k) = (s, 0i128, 0u128);
    while power != 0 {
        let term = (power / (2 * k + 1)) as i128;
        sum += if k % 2 == 0 { term } else { -term };
        power = mul_fixed(power, s2, ATAN_BITS);
        k += 1;
    }
    sum as u128
}

/// `atan(t)` for `0 <= t <= 1`, with [`ATAN_BITS`] fraction bits: from `pi/4 - atan((1 - t) / (1 + t))`
/// above one half, so that the series has `s < 1/3`.
fn atan_fixed(t: u128) -> u128 {
    let one = 1u128 << ATAN_BITS;
    if 2 * t > one {
        return PI / 4 - atan_series(scaled_div(one - t, one + t, ATAN_BITS as i32));
    }
    atan_series(t)
}

/// The mantissa and exponent of a finite, nonzero double's magnitude: `m * 2^e`.
fn decompose(v: f64) -> (u128, i32) {
    let bits = v.abs().to_bits();
    let (e, m) = ((bits >> 52) as i32, bits & ((1 << 52) - 1));
    if e == 0 { (u128::from(m), -1074) } else { (u128::from(m | 1 << 52), e - 1075) }
}

/// `|a| / |b|` (with `|a| <= |b|`) in fixed point, rounded down.
fn ratio_fixed(a: f64, b: f64) -> u128 {
    let ((ma, ea), (mb, eb)) = (decompose(a), decompose(b));
    scaled_div(ma, mb, ATAN_BITS as i32 + ea - eb)
}

/// The fixed-point value `v / 2^frac` (`v > 0`) rounded to the nearest double, ties to even.
fn fixed_to_double(v: u128, frac: u32) -> f64 {
    let bits = 128 - v.leading_zeros() as i32;
    let drop = bits - 53;
    let (mut kept, rest, half) =
        if drop <= 0 { (v << -drop, 0, 0) } else { (v >> drop, v & ((1 << drop) - 1), 1 << (drop - 1)) };
    if rest > half || (rest == half && rest != 0 && kept & 1 == 1) {
        kept += 1;
    }
    let e = drop - frac as i32;
    kept as f64 * f64::from_bits(((1023 + e) as u64) << 52)
}

/// The angle of the point `(x, y)`, the arctangent of `y / x` in `[-pi, pi]`, to the nearest double:
/// the same on every host, which the host's `atan2` need not be. The special values are C99's, as glibc
/// gives them.
///
/// The angle is the arctangent of the smaller magnitude over the larger one, in fixed point with
/// [`ATAN_BITS`] fraction bits (absolute error below 2^-110), then mirrored into the right quadrant.
/// Where x > 0 and the ratio is below 2^-40, the angle is the ratio itself, and IEEE division rounds it correctly.
pub fn atan2(y: f64, x: f64) -> f64 {
    if y.is_nan() || x.is_nan() {
        return x + y;
    }
    let angle = |a: u128| fixed_to_double(a, ATAN_BITS);
    let (pi, pi_2, pi_4) = (angle(PI), angle(PI / 2), angle(PI / 4));
    if y == 0.0 || x == 0.0 {
        return match (x.is_sign_negative(), y == 0.0) {
            (false, true) => y,
            (true, true) => f64::copysign(pi, y),
            (_, false) => f64::copysign(pi_2, y),
        };
    }
    if x.is_infinite() || y.is_infinite() {
        let mag = match (x.is_infinite(), y.is_infinite(), x > 0.0) {
            (true, true, true) => pi_4,
            (true, true, false) => angle(3 * PI / 4),
            (false, true, _) => pi_2,
            (true, false, true) => return f64::copysign(0.0, y),
            (true, false, false) => pi,
            (false, false, _) => unreachable!("both finite"),
        };
        return f64::copysign(mag, y);
    }
    let (ax, ay) = (x.abs(), y.abs());
    if ax >= ay {
        if x > 0.0 && ay / ax < TINY_RATIO {
            return y / x;
        }
        let a = atan_fixed(ratio_fixed(ay, ax));
        let a = if x < 0.0 { PI - a } else { a };
        f64::copysign(angle(a), y)
    } else {
        let a = PI / 2 - atan_fixed(ratio_fixed(ax, ay));
        let a = if x < 0.0 { PI - a } else { a };
        f64::copysign(angle(a), y)
    }
}

/// Below this ratio the arctangent is the ratio, to the last bit: `2^-40`.
const TINY_RATIO: f64 = 1.0 / 1_099_511_627_776.0;

#[cfg(test)]
mod tests {
    use super::*;

    const DOUBLE: Round = Round { mode: Mode::Nearest, bits: 53 };

    fn f(v: f64) -> F80 {
        F80::from_f64(v)
    }

    /// Deterministic doubles of mixed signs and magnitudes, normal range.
    fn samples() -> Vec<f64> {
        let mut s = 0x2545_f491_4f6c_dd1du64;
        let mut out = vec![1.0, -1.0, 0.5, 3.0, 1e-300, 1e300, 0.1, -0.7, 2.0f64.sqrt()];
        for _ in 0..4000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let exp = 1023 - 40 + (s >> 56) % 80;
            out.push(f64::from_bits((s & 0x800f_ffff_ffff_ffff) | exp << 52));
        }
        out
    }

    #[test]
    fn at_double_precision_the_operations_match_ieee_doubles() {
        let v = samples();
        for w in v.windows(2) {
            let (a, b) = (w[0], w[1]);
            assert_eq!(f(a).mul(f(b), DOUBLE), f(a * b), "{a} * {b}");
            assert_eq!(f(a).sub(f(b), DOUBLE), f(a - b), "{a} - {b}");
            if (a / b).is_normal() {
                assert_eq!(f(a).div(f(b), DOUBLE), f(a / b), "{a} / {b}");
            }
            assert_eq!(f(a).add(f(b), DOUBLE), f(a + b), "{a} + {b}");
            assert_eq!(f(a.abs()).sqrt(DOUBLE), f(a.abs().sqrt()), "sqrt {a}");
            let want = match a.partial_cmp(&b).unwrap() {
                std::cmp::Ordering::Less => Rel::Less,
                std::cmp::Ordering::Equal => Rel::Equal,
                std::cmp::Ordering::Greater => Rel::Greater,
            };
            assert_eq!(f(a).compare(f(b)), want);
        }
    }

    #[test]
    fn round_to_int_matches_the_host_in_every_mode() {
        let mut v = samples();
        v.extend([0.5, -0.5, 1.5, 2.5, -2.5, 0.25, -0.75, 1e18, -0.0, 0.0, 4503599627370495.5]);
        for a in v {
            assert_eq!(f(a).round_to_int(Mode::Zero), f(a.trunc()), "trunc {a}");
            assert_eq!(f(a).round_to_int(Mode::Down), f(a.floor()), "floor {a}");
            assert_eq!(f(a).round_to_int(Mode::Up), f(a.ceil()), "ceil {a}");
            assert_eq!(f(a).round_to_int(Mode::Nearest), f(a.round_ties_even()), "nearest {a}");
        }
        // 2^64 - 1/2 needs all 64 bits; nearest-even carries into the exponent.
        let big = F80 { mant: !0, se: 0x403d };
        assert_eq!(big.round_to_int(Mode::Nearest), F80 { mant: 1 << 63, se: 0x403e });
        assert_eq!(big.round_to_int(Mode::Zero), F80 { mant: !1, se: 0x403d });
        let inf = F80::inf(true);
        assert_eq!(inf.round_to_int(Mode::Zero), inf);
        let snan = F80 { mant: 0x8000_0000_0000_0001, se: 0x7fff };
        assert_eq!(snan.round_to_int(Mode::Zero), F80 { mant: 0xc000_0000_0000_0001, se: 0x7fff });
        assert_eq!(F80 { mant: 1, se: 0x3fff }.round_to_int(Mode::Zero), DEFAULT_NAN);
        assert_eq!(F80 { mant: 1, se: 0 }.round_to_int(Mode::Up), ONE);
    }

    #[test]
    fn extended_precision_values() {
        let e = Round::EXTENDED;
        assert_eq!(f(2.0).sqrt(e), F80 { mant: 0xb504_f333_f9de_6484, se: 0x3fff });
        assert_eq!(f(3.0).sqrt(e), F80 { mant: 0xddb3_d742_c265_539e, se: 0x3fff });
        assert_eq!(f(4.0).sqrt(e), F80 { mant: 1 << 63, se: 0x4000 });
        // 1 - 2^-64 is exact at 64 bits, not at 53.
        let tiny = F80 { mant: 1 << 63, se: 0x3fff - 64 };
        assert_eq!(ONE.sub(tiny, e), F80 { mant: !0, se: 0x3ffe });
        assert_eq!(ONE.sub(tiny, DOUBLE), ONE);
        assert_eq!(ONE.sub(tiny, Round { mode: Mode::Zero, bits: 64 }), F80 { mant: !0, se: 0x3ffe });
        assert_eq!(ONE.sub(tiny, Round { mode: Mode::Down, bits: 53 }), f(1.0 - f64::EPSILON / 2.0));
        let third = F80 { mant: 0xaaaa_aaaa_aaaa_aaab, se: 0x3ffd };
        assert_eq!(third.mul(f(3.0), e), ONE);
        assert_eq!(third.mul(f(3.0), Round { mode: Mode::Zero, bits: 64 }), ONE);
        assert_eq!(third.mul(third, Round { mode: Mode::Nearest, bits: 24 }).mant & 0xff_ffff_ffff, 0);
    }

    #[test]
    fn logarithms() {
        // Values of the mathematical function, rounded.
        for (x, want) in [
            (2.0, std::f64::consts::LN_2),
            (10.0, std::f64::consts::LN_10),
            (std::f64::consts::E, 1.0),
            (1.0, 0.0),
            (f64::MAX, 709.782712893384),
            (f64::from_bits(1), -744.4400719213812),
            (1.0 + f64::EPSILON, f64::EPSILON * (1.0 - f64::EPSILON / 2.0)),
            // Just past half way between two doubles.
            (1.0 - f64::EPSILON, -f64::EPSILON * (1.0 + f64::EPSILON)),
            (1.0 - f64::EPSILON / 2.0, -f64::EPSILON / 2.0),
            (f64::INFINITY, f64::INFINITY),
        ] {
            assert_eq!(ln(x), want, "ln {x:e}");
        }
        // Never more than one unit in the last place from the host's.
        for x in samples().into_iter().map(f64::abs) {
            let (a, b) = (ln(x), x.ln());
            assert!(a.to_bits().abs_diff(b.to_bits()) <= 1, "ln {x:e}: {a:e}, {b:e}");
        }
        let log = |x: f64| f(x).log2_times(f(3.0), Mode::Nearest).map(F80::to_f64);
        assert_eq!((log(8.0), log(0.0), log(-1.0), log(f64::NAN)), (Some(9.0), None, None, None));
    }

    #[test]
    fn division_by_zero_and_whole_numbers() {
        let e = Round::EXTENDED;
        let inf = F80::inf(false);
        assert_eq!(ONE.div(f(3.0), e), F80 { mant: 0xaaaa_aaaa_aaaa_aaab, se: 0x3ffd });
        assert_eq!(ONE.div(f(-0.0), e), F80::inf(true));
        assert_eq!((ZERO.div(ZERO, e), inf.div(inf, e)), (DEFAULT_NAN, DEFAULT_NAN));
        assert_eq!((ONE.div(inf, e), inf.div(f(-2.0), e)), (ZERO, F80::inf(true)));
        let tiny = F80 { mant: 1, se: 0 };
        assert_eq!((tiny.div(tiny, e), tiny.div(f(2.0), e)), (ONE, ZERO));
        let mut fpu = Fpu::default();
        fpu.push(ONE);
        fpu.divide(0, ONE, f(4.0));
        assert_eq!((fpu.st(0), fpu.sw & 0x80ff), (f(0.25), 0));
        fpu.divide(0, ONE, ZERO);
        assert_eq!((fpu.st(0), fpu.sw & 0x80ff), (inf, 0x04));
        fpu.cw = 0x037b;
        fpu.divide(0, ONE, ZERO);
        assert_eq!(fpu.sw & 0x80ff, 0x8084);
        assert_eq!((f(2.5).to_i32(Mode::Nearest), f(-2.5).to_i32(Mode::Down)), (2, -3));
        assert_eq!((inf.to_i32(Mode::Zero), f(2147483647.5).to_i32(Mode::Nearest)), (i32::MIN, i32::MIN));
        assert_eq!((f(-2.0).abs(), f(2.0).negated()), (f(2.0), f(-2.0)));
    }

    #[test]
    fn special_operands() {
        let e = Round::EXTENDED;
        let inf = F80::inf(false);
        assert_eq!(inf.mul(ZERO, e), DEFAULT_NAN);
        assert_eq!(inf.sub(inf, e), DEFAULT_NAN);
        assert_eq!(inf.add(inf, e), inf);
        assert_eq!(ONE.sub(inf, e), F80::inf(true));
        assert_eq!(f(-1.0).sqrt(e), DEFAULT_NAN);
        assert_eq!(f(-0.0).sqrt(e), f(-0.0));
        assert_eq!(inf.sqrt(e), inf);
        assert_eq!(ONE.sub(ONE, e), ZERO);
        assert_eq!(ONE.sub(ONE, Round { mode: Mode::Down, bits: 64 }), f(-0.0));
        assert_eq!(f(-0.0).add(f(-0.0), e), f(-0.0));
        let unnormal = F80 { mant: 1, se: 0x3fff };
        assert_eq!(unnormal.mul(ONE, e), DEFAULT_NAN);
        assert_eq!(unnormal.compare(ONE), Rel::Unordered);
        let qnan = F80 { mant: 0xc000_0000_0000_0001, se: 0x7fff };
        let snan = F80 { mant: 0x8000_0000_0000_0002, se: 0x7fff };
        assert_eq!(qnan.add(ONE, e), qnan);
        assert_eq!(ONE.mul(snan, e), F80 { mant: 0xc000_0000_0000_0002, se: 0x7fff });
        assert_eq!(snan.add(qnan, e), qnan, "a quiet NaN wins over a signalling one");
        assert_eq!(qnan.sqrt(e), qnan);
        assert_eq!(qnan.compare(ONE), Rel::Unordered);
        assert_eq!(ZERO.compare(f(-0.0)), Rel::Equal);
        // Overflow: infinity, or the largest finite number when rounding toward zero.
        let big = F80 { mant: 1 << 63, se: 0x7ffe };
        assert_eq!(big.mul(f(2.0), e), inf);
        assert_eq!(big.mul(f(2.0), Round { mode: Mode::Zero, bits: 53 }), F80 { mant: !0 << 11, se: 0x7ffe });
        // Underflow to a denormal, and the denormal operand path.
        let small = F80 { mant: 1 << 63, se: 1 };
        let half_small = small.mul(f(0.5), e);
        assert_eq!(half_small, F80 { mant: 1 << 62, se: 0 });
        assert_eq!(half_small.mul(f(2.0), e), small);
        assert_eq!(half_small.add(half_small, e), small);
        assert_eq!(F80 { mant: 1 << 60, se: 0 }.sqrt(e).se, 0x3fff - 8193);
    }

    #[test]
    fn conversion_to_double_follows_the_rounding_mode() {
        let x = F80 { mant: 0x8000_0000_0000_0401, se: 0x3fff };
        assert_eq!(x.to_f64_mode(Mode::Nearest), 1.0 + f64::EPSILON);
        assert_eq!(x.to_f64_mode(Mode::Zero), 1.0);
        assert_eq!(x.to_f64_mode(Mode::Up), 1.0 + f64::EPSILON);
        assert_eq!(F80 { mant: 0x8000_0000_0000_0400, se: 0x3fff }.to_f64_mode(Mode::Nearest), 1.0, "tie to even");
        assert_eq!(F80 { mant: 0x8000_0000_0000_0001, se: 0x3fff }.to_f64_mode(Mode::Nearest), 1.0);
        let neg = F80 { mant: 0x8000_0000_0000_0001, se: 0xbfff };
        assert_eq!(neg.to_f64_mode(Mode::Down), -(1.0 + f64::EPSILON));
        assert_eq!(F80 { mant: 1 << 63, se: 0x7ffe }.to_f64_mode(Mode::Zero), f64::MAX);
        assert_eq!(F80 { mant: 1 << 63, se: 0x7ffe }.to_f64_mode(Mode::Nearest), f64::INFINITY);
        assert_eq!(F80 { mant: 1 << 63, se: 0x3fff - 1074 }.to_f64_mode(Mode::Nearest), 5e-324);
        assert_eq!(F80 { mant: 1 << 63, se: 0x3fff - 2000 }.to_f64_mode(Mode::Up), 5e-324);
        assert_eq!(F80 { mant: 1 << 63, se: 0x3fff - 2000 }.to_f64_mode(Mode::Nearest), 0.0);
        assert!(F80 { mant: 1, se: 0x3fff }.to_f64_mode(Mode::Nearest).is_nan());
        assert_eq!(ZERO.to_f64_mode(Mode::Up), 0.0);
        for v in samples() {
            assert_eq!(f(v).to_f64_mode(Mode::Up), v);
        }
    }

    #[test]
    fn the_register_stack() {
        let mut s = Fpu::default();
        assert_eq!((s.top(), s.tag_word()), (0, 0xffff));
        s.push(ONE);
        s.push(ZERO);
        assert_eq!((s.top(), s.st(0), s.st(1), s.st_empty(1), s.st_empty(2)), (6, ZERO, ONE, false, true));
        assert_eq!(s.tag_word(), 0x1fff, "R6 zero, R7 valid");
        s.xch(1);
        assert_eq!((s.st(0), s.st(1)), (ONE, ZERO));
        s.set_st(1, F80::inf(false));
        assert_eq!(s.tag_word(), 0x8fff);
        assert_eq!(s.pop(), ONE);
        assert_eq!((s.top(), s.empty), (7, 0x7f));
        assert_eq!(s.regs[6], ONE, "a pop leaves the value in the register");
        s.set_cc(Rel::Unordered.cc() | cc::C1);
        assert_eq!(s.sw, 0x3800 | 0x4500 | 0x200);
        s.set_cc(Rel::Less.cc());
        assert_eq!(s.sw & 0x4700, 0x0300);
        assert_eq!(Fpu::empty_of_tags(0xfff0), 0xfc);
        assert_eq!(Round::from_cw(0x027f), DOUBLE);
        assert_eq!(Round::from_cw(0x0c7f), Round { mode: Mode::Zero, bits: 24 });
        assert_eq!(Round::from_cw(0x077f).mode, Mode::Down);
        assert_eq!(Round::from_cw(0x0b7f), Round { mode: Mode::Up, bits: 64 });
        assert_eq!(Rel::Greater.cc(), 0);
        assert_eq!(Rel::Equal.cc(), cc::C3);
    }

    /// Golden values from an independent 90-digit reference (Decimal, Taylor series), rounded to double.
    /// The first seven are operand pairs where glibc's `atan2` is one ulp off the correctly rounded result.
    #[test]
    fn atan2_is_the_correctly_rounded_angle() {
        let golden: [(f64, f64, f64); 21] = [
            (-1879.0, 677.0, -1.2249769337522813),
            (551.0, -1641.0, 2.8176499214844513),
            (1983.0, -1669.0, 2.270425143461145),
            (556.0, 1873.0, 0.28856436210874614),
            (-306.0, -1163.0, -2.884311263077984),
            (-1484.0, 610.0, -1.1807994938832245),
            (160.0, 1380.0, 0.11542666036692471),
            (3.0, 4.0, 0.6435011087932844),
            (-3.0, 4.0, -0.6435011087932844),
            (1.0, 1.0, std::f64::consts::FRAC_PI_4),
            (-1.0, -1.0, -2.356194490192345),
            (1.0, -1.0, 2.356194490192345),
            (0.5, 2.0, 0.24497866312686414),
            (1e-300, 1.0, 1e-300),
            (1.0, -1e-300, std::f64::consts::FRAC_PI_2),
            (7.0, -2.0, 1.849095985800008),
            (-2.0, -7.0, -2.8632929945846817),
            (1000.0, 1.0, 1.5697963271282298),
            (-1.0, 1000.0, -0.0009999996666668666),
            (123456.0, 789.0, 1.5644054729015402),
            (-0.3, 0.2, -0.982793723247329),
        ];
        for (y, x, want) in golden {
            assert_eq!(atan2(y, x).to_bits(), want.to_bits(), "atan2({y}, {x})");
        }
    }

    #[test]
    fn atan2_special_values_are_c99s() {
        let pi = std::f64::consts::PI;
        let inf = f64::INFINITY;
        assert_eq!(atan2(0.0, 1.0).to_bits(), 0.0f64.to_bits());
        assert_eq!(atan2(-0.0, 1.0).to_bits(), (-0.0f64).to_bits());
        assert_eq!(atan2(0.0, -1.0), pi);
        assert_eq!(atan2(-0.0, -1.0), -pi);
        assert_eq!(atan2(0.0, 0.0).to_bits(), 0.0f64.to_bits());
        assert_eq!(atan2(-0.0, -0.0), -pi);
        assert_eq!(atan2(1.0, 0.0), pi / 2.0);
        assert_eq!(atan2(-1.0, -0.0), -pi / 2.0);
        assert_eq!(atan2(inf, 1.0), pi / 2.0);
        assert_eq!(atan2(-inf, -1.0), -pi / 2.0);
        assert_eq!(atan2(1.0, inf).to_bits(), 0.0f64.to_bits());
        assert_eq!(atan2(-1.0, -inf), -pi);
        assert_eq!(atan2(inf, inf), pi / 4.0);
        assert_eq!(atan2(inf, -inf), 3.0 * pi / 4.0);
        assert!(atan2(f64::NAN, 1.0).is_nan() && atan2(1.0, f64::NAN).is_nan());
    }

    #[test]
    fn atan2_is_odd_in_y_and_mirrors_across_the_y_axis() {
        let pi = std::f64::consts::PI;
        for (y, x) in [(0.3, 0.7), (5.0, -2.0), (1e-9, 3.0), (2.0, 1e-9), (1e200, 1e-200), (3e-310, 1.0)] {
            assert_eq!(atan2(-y, x), -atan2(y, x), "odd in y at ({y}, {x})");
            // For y > 0, the angles of (x, y) and (-x, y) are supplementary: they sum to pi to within an ulp or two.
            let sum = atan2(y, x) + atan2(y, -x);
            assert!((sum - pi).abs() <= 4.0 * f64::EPSILON * pi, "supplementary at ({y}, {x}): {sum}");
        }
    }
}
