//! Arithmetic with the exact semantics of the x86 instructions the original uses.
//!
//! * Division: `div`/`idiv` take a double-width dividend (`edx:eax`, `dx:ax`, `ax`) and return
//!   `(quotient, remainder)`, truncating toward zero, or `None` where the CPU raises #DE (divisor
//!   0, or a quotient that does not fit). The original would crash there; a port decides what
//!   to do (`docs/ARCHITECTURE.md`: panic with the address in debug, log in release).
//! * Shifts and rotates mask the count to 5 bits, as the CPU does for every operand size.
//! * Carry chains without flags: [`adc`], [`sbb`], [`carry_mask`] (`sbb r, r`), [`neg_carry`].
//! * [`F80`]: the x87 80-bit format, only conversions for now (stubs until a batch needs more).

macro_rules! div {
    ($div:ident, $idiv:ident, $u:ty, $wu:ty, $i:ty, $wi:ty) => {
        #[doc = concat!("`div` of a `", stringify!($wu), "` dividend by a `", stringify!($u), "`.")]
        pub fn $div(dividend: $wu, divisor: $u) -> Option<($u, $u)> {
            if divisor == 0 {
                return None;
            }
            let q = dividend / divisor as $wu;
            let r = dividend % divisor as $wu;
            <$u>::try_from(q).ok().map(|q| (q, r as $u))
        }

        #[doc = concat!("`idiv` of a `", stringify!($wi), "` dividend by an `", stringify!($i), "`.")]
        pub fn $idiv(dividend: $wi, divisor: $i) -> Option<($i, $i)> {
            if divisor == 0 {
                return None;
            }
            // Cannot overflow: the dividend is wider than the divisor.
            let q = dividend / divisor as $wi;
            let r = dividend % divisor as $wi;
            <$i>::try_from(q).ok().map(|q| (q, r as $i))
        }
    };
}
div!(div8, idiv8, u8, u16, i8, i16);
div!(div16, idiv16, u16, u32, i16, i32);
div!(div32, idiv32, u32, u64, i32, i64);

/// `edx:eax` as one 64-bit value.
pub const fn edx_eax(edx: u32, eax: u32) -> u64 {
    (edx as u64) << 32 | eax as u64
}

/// `cdq`: the EDX that sign-extends `eax`.
pub const fn cdq(eax: u32) -> u32 {
    ((eax as i32) >> 31) as u32
}

macro_rules! shifts {
    ($($u:ty, $i:ty, $shl:ident, $shr:ident, $sar:ident, $rol:ident, $ror:ident;)*) => {$(
        #[doc = concat!("`shl` on ", stringify!($u), " (count masked to 5 bits; 8/16-bit results can reach 0).")]
        pub const fn $shl(v: $u, count: u8) -> $u {
            ((v as u32 as u64) << (count & 31)) as $u
        }
        #[doc = concat!("`shr` on ", stringify!($u), ".")]
        pub const fn $shr(v: $u, count: u8) -> $u {
            ((v as u32) >> (count & 31)) as $u
        }
        #[doc = concat!("`sar` on ", stringify!($i), " (counts past the width fill with the sign).")]
        pub const fn $sar(v: $i, count: u8) -> $i {
            ((v as i32) >> (count & 31)) as $i
        }
        #[doc = concat!("`rol` on ", stringify!($u), ".")]
        pub const fn $rol(v: $u, count: u8) -> $u {
            v.rotate_left((count & 31) as u32)
        }
        #[doc = concat!("`ror` on ", stringify!($u), ".")]
        pub const fn $ror(v: $u, count: u8) -> $u {
            v.rotate_right((count & 31) as u32)
        }
    )*};
}
shifts! {
    u8, i8, shl8, shr8, sar8, rol8, ror8;
    u16, i16, shl16, shr16, sar16, rol16, ror16;
    u32, i32, shl32, shr32, sar32, rol32, ror32;
}

/// `adc`: `a + b + cf`, and the carry out.
pub const fn adc(a: u32, b: u32, cf: bool) -> (u32, bool) {
    let s = a as u64 + b as u64 + cf as u64;
    (s as u32, s > u32::MAX as u64)
}

/// `sbb`: `a - b - cf`, and the borrow out (CF).
pub const fn sbb(a: u32, b: u32, cf: bool) -> (u32, bool) {
    let d = (a as u64).wrapping_sub(b as u64).wrapping_sub(cf as u64);
    (d as u32, (a as u64) < b as u64 + cf as u64)
}

/// `sbb r, r`: all ones if CF is set, else 0.
pub const fn carry_mask(cf: bool) -> u32 {
    0u32.wrapping_sub(cf as u32)
}

/// `neg`: the result and CF (set unless the operand is 0).
pub const fn neg_carry(v: u32) -> (u32, bool) {
    (v.wrapping_neg(), v != 0)
}

/// EFLAGS status bits, for ports whose `flags` output must match the original.
pub mod flags {
    pub const CF: u32 = 1 << 0;
    pub const PF: u32 = 1 << 2;
    pub const AF: u32 = 1 << 4;
    pub const ZF: u32 = 1 << 6;
    pub const SF: u32 = 1 << 7;
    pub const OF: u32 = 1 << 11;

    /// PF, ZF and SF of a result `r` that is `bits` wide (8, 16 or 32).
    pub const fn pzs(r: u32, bits: u32) -> u32 {
        let r = r & (u32::MAX >> (32 - bits));
        let mut f = 0;
        if (r as u8).count_ones().is_multiple_of(2) {
            f |= PF;
        }
        if r == 0 {
            f |= ZF;
        }
        if r >> (bits - 1) & 1 != 0 {
            f |= SF;
        }
        f
    }

    /// `and`/`or`/`xor`/`test` on `bits`-wide operands: CF, OF and AF clear (AF is undefined on
    /// the CPU; the emulator clears it).
    pub const fn logic(r: u32, bits: u32) -> u32 {
        pzs(r, bits)
    }

    /// `add a, b` (32-bit).
    pub const fn add32(a: u32, b: u32) -> u32 {
        let (r, carry) = a.overflowing_add(b);
        let mut f = pzs(r, 32);
        if carry {
            f |= CF;
        }
        if (a ^ b ^ r) & 0x10 != 0 {
            f |= AF;
        }
        if (a ^ r) & (b ^ r) & 0x8000_0000 != 0 {
            f |= OF;
        }
        f
    }

    /// `shl v, count` (32-bit) for a masked count of 1-31: CF is the last bit shifted out, OF
    /// is CF xor the result's sign (defined by the CPU for a count of 1 only; the emulator uses
    /// this rule for every count), AF clear (undefined). A count of 0 changes no flags.
    pub const fn shl32(v: u32, count: u8) -> u32 {
        let c = (count & 31) as u32;
        assert!(c != 0, "shl by 0 leaves the flags alone");
        let before = v << (c - 1);
        let r = before << 1;
        let mut f = pzs(r, 32);
        if before & 0x8000_0000 != 0 {
            f |= CF;
        }
        if (before ^ r) & 0x8000_0000 != 0 {
            f |= OF;
        }
        f
    }
}

/// An x87 80-bit extended value as stored by `fstp tbyte`: 64-bit significand with an explicit
/// integer bit, 15-bit exponent (bias 16383) and the sign in bit 15 of `se`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct F80 {
    pub mant: u64,
    pub se: u16,
}

impl F80 {
    /// Its 10 bytes in memory.
    pub fn to_le_bytes(self) -> [u8; 10] {
        let mut b = [0; 10];
        b[..8].copy_from_slice(&self.mant.to_le_bytes());
        b[8..].copy_from_slice(&self.se.to_le_bytes());
        b
    }

    pub fn from_le_bytes(b: [u8; 10]) -> F80 {
        F80 { mant: u64::from_le_bytes(b[..8].try_into().unwrap()), se: u16::from_le_bytes([b[8], b[9]]) }
    }

    /// `fld qword`: exact (every double is representable).
    pub fn from_f64(v: f64) -> F80 {
        let bits = v.to_bits();
        let sign = ((bits >> 63) as u16) << 15;
        let exp = ((bits >> 52) & 0x7ff) as i32;
        let frac = bits & ((1 << 52) - 1);
        match exp {
            0 if frac == 0 => F80 { mant: 0, se: sign },
            0 => {
                // Subnormal: normalise.
                let lz = frac.leading_zeros() as i32; // >= 12
                let mant = frac << lz;
                let e = 1 - 1023 + 16383 - (lz - 11);
                F80 { mant, se: sign | e as u16 }
            }
            0x7ff => F80 { mant: 1 << 63 | frac << 11, se: sign | 0x7fff },
            _ => F80 { mant: 1 << 63 | frac << 11, se: sign | (exp - 1023 + 16383) as u16 },
        }
    }

    /// `fstp qword` with the default rounding (to nearest, ties to even). Overflow gives
    /// infinity, underflow a subnormal or zero; NaNs keep their top payload bits.
    pub fn to_f64(self) -> f64 {
        let sign = ((self.se >> 15) as u64) << 63;
        let e = (self.se & 0x7fff) as i32;
        if e == 0x7fff {
            let frac = (self.mant << 1) >> 12;
            let nan = self.mant << 1 != 0;
            return f64::from_bits(sign | 0x7ff << 52 | if nan { frac | 1 << 51 } else { 0 });
        }
        if self.mant == 0 {
            return f64::from_bits(sign);
        }
        // Normalise (pseudo-denormals and unnormals included), then the target exponent.
        let lz = self.mant.leading_zeros() as i32;
        let mant = self.mant << lz;
        let mut exp = e - 16383 - lz + 1023;
        // Bits to drop from the 64-bit significand: 11 for a normal double, more below.
        let drop = if exp >= 1 { 11 } else { 11 + (1 - exp) };
        if drop > 64 {
            return f64::from_bits(sign);
        }
        let (kept, rest, half) = if drop == 64 {
            (0, mant, 1u64 << 63)
        } else {
            (mant >> drop, mant & ((1u64 << drop) - 1), 1u64 << (drop - 1))
        };
        let mut m = kept + u64::from(rest > half || (rest == half && kept & 1 == 1));
        if exp < 1 {
            // Subnormal (or rounded up into the smallest normal, which the bit layout handles).
            return f64::from_bits(sign | m);
        }
        if m == 1 << 53 {
            m >>= 1;
            exp += 1;
        }
        if exp >= 0x7ff {
            return f64::from_bits(sign | 0x7ff << 52);
        }
        f64::from_bits(sign | (exp as u64) << 52 | (m & ((1 << 52) - 1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_flags() {
        use flags::*;
        assert_eq!(logic(0, 8), ZF | PF);
        assert_eq!(logic(0x100, 8), ZF | PF, "only the operand width counts");
        assert_eq!(logic(0x80, 8), SF);
        assert_eq!(add32(0xffff_ffff, 1), CF | ZF | PF | AF);
        assert_eq!(add32(0x7fff_ffff, 1), OF | SF | PF | AF);
        assert_eq!(add32(0x114, 0x49a0c8), 0);
        assert_eq!(shl32(0x4000_0000, 2), ZF | PF | CF | OF);
        assert_eq!(shl32(0x2000_0000, 2), SF | PF | OF);
        assert_eq!(shl32(3, 1), PF);
    }

    #[test]
    fn division_truncates_and_faults_like_the_cpu() {
        assert_eq!(idiv32(-7, 2), Some((-3, -1)));
        assert_eq!(idiv32(7, -2), Some((-3, 1)));
        assert_eq!(idiv32(edx_eax(cdq(-7i32 as u32), -7i32 as u32) as i64, 2), Some((-3, -1)));
        assert_eq!(idiv32(1, 0), None);
        assert_eq!(idiv32(i32::MIN as i64, -1), None, "quotient 2^31 overflows");
        assert_eq!(idiv32(1 << 40, 2), None);
        assert_eq!(div32(edx_eax(1, 0), 2), Some((0x8000_0000, 0)));
        assert_eq!(div32(edx_eax(2, 0), 2), None);
        assert_eq!(div32(10, 0), None);
        assert_eq!(div16(0xffff, 0x10), Some((0xfff, 0xf)));
        assert_eq!(idiv16(32768, -1), Some((-32768, 0)));
        assert_eq!(idiv16(-32768, -1), None);
        assert_eq!(idiv16(32767, -1), Some((-32767, 0)));
        assert_eq!(idiv8(-128, 1), Some((-128, 0)));
        assert_eq!(idiv8(-129, 1), None);
        assert_eq!(div8(0x1ff, 2), Some((0xff, 1)));
        assert_eq!(div8(0x200, 2), None);
        assert_eq!(div8(0xff, 2), Some((0x7f, 1)));
        assert_eq!(div8(1, 0), None);
        assert_eq!(idiv8(1, 0), None);
        assert_eq!(div16(1, 0), None);
        assert_eq!(idiv16(1, 0), None);
    }

    #[test]
    fn cdq_sign_extends() {
        assert_eq!((cdq(5), cdq(0x8000_0000), cdq(0)), (0, 0xffff_ffff, 0));
        assert_eq!(edx_eax(0x1234, 0x5678), 0x1234_0000_5678);
    }

    #[test]
    fn shifts_mask_the_count() {
        assert_eq!(shl32(1, 33), 2);
        assert_eq!(shl16(1, 16), 0, "16-bit operand, count 16 is not masked away");
        assert_eq!(shl8(0x81, 1), 0x02);
        assert_eq!(shl8(1, 31), 0);
        assert_eq!(shr32(0x8000_0000, 31), 1);
        assert_eq!(shr32(0x8000_0000, 32), 0x8000_0000, "count 32 masks to 0");
        assert_eq!(shr16(0x8000, 20), 0);
        assert_eq!(shr8(0x80, 7), 1);
        assert_eq!(sar32(-8, 1), -4);
        assert_eq!(sar32(-1, 31), -1);
        assert_eq!(sar32(-8, 32), -8);
        assert_eq!(sar16(-0x4000, 20), -1);
        assert_eq!(sar16(0x4000, 20), 0);
        assert_eq!(sar8(-128, 7), -1);
        assert_eq!(sar8(64, 3), 8);
        assert_eq!(rol32(0x8000_0001, 1), 3);
        assert_eq!(rol32(0x1234_5678, 32), 0x1234_5678);
        assert_eq!(ror32(3, 1), 0x8000_0001);
        assert_eq!(rol16(0x8001, 17), 3);
        assert_eq!(ror16(3, 1), 0x8001);
        assert_eq!(rol8(0x81, 9), 0x03);
        assert_eq!(ror8(0x03, 1), 0x81);
    }

    #[test]
    fn carry_chains() {
        assert_eq!(adc(u32::MAX, 0, true), (0, true));
        assert_eq!(adc(u32::MAX, u32::MAX, true), (u32::MAX, true));
        assert_eq!(adc(1, 2, false), (3, false));
        assert_eq!(sbb(0, 0, true), (u32::MAX, true));
        assert_eq!(sbb(5, 5, false), (0, false));
        assert_eq!(sbb(5, 4, true), (0, false));
        assert_eq!(sbb(0, u32::MAX, true), (0, true));
        assert_eq!((carry_mask(true), carry_mask(false)), (u32::MAX, 0));
        assert_eq!((neg_carry(0), neg_carry(1)), ((0, false), (u32::MAX, true)));
    }

    #[test]
    fn f80_round_trips_doubles() {
        for v in [
            0.0,
            -0.0,
            1.0,
            -2.5,
            1.0 / 3.0,
            f64::MAX,
            f64::MIN_POSITIVE,
            5e-324,
            -1.5e-310,
            f64::INFINITY,
            f64::NEG_INFINITY,
            123456.789,
        ] {
            let x = F80::from_f64(v);
            assert_eq!(x.to_f64().to_bits(), v.to_bits(), "{v:e}");
            assert_eq!(F80::from_le_bytes(x.to_le_bytes()), x);
        }
        assert!(F80::from_f64(f64::NAN).to_f64().is_nan());
        assert_eq!(F80::from_f64(1.0), F80 { mant: 1 << 63, se: 0x3fff });
        assert_eq!(F80::from_f64(5e-324), F80 { mant: 1 << 63, se: (0x3fff - 1074) as u16 });
    }

    #[test]
    fn f80_to_f64_rounds_to_nearest_even() {
        let one = 1u64 << 63;
        let f = |mant: u64, se: u16| F80 { mant, se }.to_f64();
        assert_eq!(f(one | 1 << 10, 0x3fff), 1.0, "a tie rounds to the even 1.0");
        assert_eq!(f(one | 3 << 10, 0x3fff), 1.0 + 2f64.powi(-51), "a tie rounds up to even");
        assert_eq!(f(one | ((1 << 10) + 1), 0x3fff), 1.0 + f64::EPSILON);
        assert_eq!(f(u64::MAX, 0x3fff), 2.0, "carry into the exponent");
        assert_eq!(f(u64::MAX, 0x3fff + 1023), f64::INFINITY, "overflow after rounding");
        assert_eq!(f(one, 0x7ffe), f64::INFINITY);
        assert_eq!(f(one, 1), 0.0, "far below the smallest subnormal");
        assert_eq!(f(one, 0x3fff - 1075), 0.0, "half the smallest subnormal ties to 0");
        assert_eq!(f(one | 1, 0x3fff - 1075), 5e-324, "just above half rounds up");
        assert_eq!(f(u64::MAX, 0x3fff - 1023), f64::MIN_POSITIVE, "rounds up into the normals");
        assert_eq!(f(one >> 1, 0x4000), 1.0, "an unnormal is normalised");
        assert_eq!(F80 { mant: 0, se: 0x8000 }.to_f64().to_bits(), (-0.0f64).to_bits());
    }
}
