//! String, character and fill routines of the C runtime.

use crate::port::{Ctx, Mem, port};

/// Guest address of the character-class table: 257 bytes indexed by `c + 1` (so index 0 is for
/// EOF), flag `0x02` = white space, `0x20` = decimal digit.
pub const CTYPE: u32 = 0x0049_5a24;
pub(crate) const SPACE: u8 = 0x02;
pub(crate) const DIGIT: u8 = 0x20;

pub(crate) fn class<M: Mem + ?Sized>(m: &M, c: u8) -> u8 {
    m.rd8(CTYPE + c.wrapping_add(1) as u32)
}

/// Guest `0x48d446`: `atoi`. Skips white space (by the class table), takes one optional sign,
/// then accumulates decimal digits in 32 bits with wrapping.
#[port(0x48d446, abi = "eax=s:u32 -> eax", check = 0x3241_e14a, clobbers = "eflags")]
pub fn atoi(ctx: &mut Ctx, s: u32) -> u32 {
    let mut p = s;
    while class(ctx, ctx.rd8(p)) & SPACE != 0 {
        p = p.wrapping_add(1);
    }
    let sign = ctx.rd8(p);
    if sign == b'+' || sign == b'-' {
        p = p.wrapping_add(1);
    }
    let mut v: u32 = 0;
    while class(ctx, ctx.rd8(p)) & DIGIT != 0 {
        v = v.wrapping_mul(10).wrapping_add(ctx.rd8(p) as u32).wrapping_sub(0x30);
        p = p.wrapping_add(1);
    }
    if sign == b'-' { v.wrapping_neg() } else { v }
}

/// The NUL-terminated string at guest address `p`, without the terminator.
pub(crate) fn cstr(ctx: &Ctx, p: u32) -> Vec<u8> {
    let mut v = Vec::new();
    let mut a = p;
    loop {
        let c = ctx.rd8(a);
        if c == 0 {
            return v;
        }
        v.push(c);
        a = a.wrapping_add(1);
    }
}

/// First occurrence of `needle` in the string at `hay`: its address, or 0. An empty needle
/// matches at `hay`; the terminator itself is never matched.
pub(crate) fn find(ctx: &Ctx, hay: u32, needle: &[u8]) -> u32 {
    if needle.is_empty() {
        return hay;
    }
    let text = cstr(ctx, hay);
    match text.windows(needle.len()).position(|w| w == needle) {
        Some(i) => hay.wrapping_add(i as u32),
        None => 0,
    }
}

/// Guest `0x48ff83`: `strstr` (haystack in EAX, needle in EDX).
#[port(0x48ff83, abi = "eax=hay:u32, edx=needle:u32 -> eax", check = 0xc7cb_e52e, clobbers = "edx, eflags")]
pub fn strstr(ctx: &mut Ctx, hay: u32, needle: u32) -> u32 {
    let n = cstr(ctx, needle);
    find(ctx, hay, &n)
}

/// Guest `0x48d4c0`: `strcmp`, reading four bytes at a time (it may read past the end of a
/// string, within the last word). Returns 0, 1 or -1.
#[port(0x48d4c0, abi = "eax=a:u32, edx=b:u32 -> eax", check = 0xafda_5720, clobbers = "edx, eflags")]
pub fn strcmp(ctx: &mut Ctx, a: u32, b: u32) -> i32 {
    let (mut pa, mut pb) = (a, b);
    loop {
        let x = ctx.rd32(pa);
        let y = ctx.rd32(pb);
        if x != y {
            return first_difference(x, y);
        }
        if x.wrapping_add(0xfefe_feff) & !y & 0x8080_8080 != 0 {
            return 0;
        }
        pa = pa.wrapping_add(4);
        pb = pb.wrapping_add(4);
    }
}

/// The result for two different words: the first differing byte (low byte first) orders them,
/// a terminator before it ends the comparison as equal.
fn first_difference(x: u32, y: u32) -> i32 {
    for i in 0..4 {
        let (p, q) = ((x >> (8 * i)) as u8, (y >> (8 * i)) as u8);
        if p != q {
            return if p < q { -1 } else { 1 };
        }
        if p == 0 {
            return 0;
        }
    }
    1 // unreachable: the words differ
}

fn lower_byte(c: u8) -> u8 {
    if c.is_ascii_uppercase() { c + 0x20 } else { c }
}

/// Guest `0x48d561`: `stricmp`. Compares ASCII-lowercased bytes; returns their difference at the
/// first mismatch or the terminator.
#[port(0x48d561, abi = "eax=a:u32, edx=b:u32 -> eax", check = 0xaca5_663c, clobbers = "edx, eflags")]
pub fn stricmp(ctx: &mut Ctx, a: u32, b: u32) -> i32 {
    let (mut pa, mut pb) = (a, b);
    loop {
        let x = lower_byte(ctx.rd8(pa));
        let y = lower_byte(ctx.rd8(pb));
        if x != y || y == 0 {
            return x as i32 - y as i32;
        }
        pa = pa.wrapping_add(1);
        pb = pb.wrapping_add(1);
    }
}

/// Guest `0x48d5a8`: `strncpy`. Copies up to `n` bytes of `src`, stopping at its terminator
/// (not copied), then pads `dst` with zero bytes to `n`. Returns `dst`.
#[port(
    0x48d5a8,
    abi = "eax=dst:u32, edx=src:u32, ebx=n:u32 -> eax",
    check = 0xc495_59f7,
    clobbers = "edx, ebx, eflags"
)]
pub fn strncpy(ctx: &mut Ctx, dst: u32, src: u32, n: u32) -> u32 {
    let (mut d, mut s, mut left) = (dst, src, n);
    while left != 0 {
        let c = ctx.rd8(s);
        if c == 0 {
            break;
        }
        s = s.wrapping_add(1);
        left -= 1;
        ctx.wr8(d, c);
        d = d.wrapping_add(1);
    }
    while left != 0 {
        left -= 1;
        ctx.wr8(d, 0);
        d = d.wrapping_add(1);
    }
    dst
}

/// Guest `0x48e940`: `tolower` for the codes 0x41..=0x5a (signed compare on all of EAX).
#[port(0x48e940, abi = "eax=c:u32 -> eax", check = 0xbae0_2550, clobbers = "eflags")]
pub fn tolower(_ctx: &mut Ctx, c: u32) -> u32 {
    if (0x41..=0x5a).contains(&(c as i32)) { c + 0x20 } else { c }
}

/// Guest `0x48d8c7`: stores `count` dwords of `fill` from `dst` (4-aligned). Returns the end.
#[port(
    0x48d8c7,
    abi = "eax=dst:u32, edx=fill:u32, ecx=count:u32 -> eax",
    check = 0x501f_daff,
    clobbers = "ecx, eflags"
)]
pub fn fill_dwords(ctx: &mut Ctx, dst: u32, fill: u32, count: u32) -> u32 {
    let mut p = dst;
    for _ in 0..count {
        ctx.wr32(p, fill);
        p = p.wrapping_add(4);
    }
    p
}

/// Guest `0x48d890`: the fill behind `memset`. Stores `count` bytes from `dst`, taking them
/// from `fill` and rotating it right by 8 after each byte until `dst` is 4-aligned; then whole
/// dwords of the (rotated) `fill`; then up to three bytes `dl`, `dh`, `dl`. The caller passes a
/// byte replicated in all four lanes, which makes this a plain `memset`.
#[port(
    0x48d890,
    frame = 0x4,
    abi = "eax=dst:u32, edx=fill:u32, ecx=count:u32",
    check = 0x8131_1202,
    clobbers = "eax, edx, ecx, eflags"
)]
pub fn fill(ctx: &mut Ctx, dst: u32, fill: u32, count: u32) {
    if count == 0 {
        return;
    }
    let (mut p, mut v, mut left) = (dst, fill, count);
    while p & 3 != 0 {
        ctx.wr8(p, v as u8);
        p = p.wrapping_add(1);
        v = v.rotate_right(8);
        left -= 1;
        if left == 0 {
            return;
        }
    }
    p = fill_dwords(ctx, p, v, left >> 2);
    let tail = left & 3;
    if tail >= 1 {
        ctx.wr8(p, v as u8);
    }
    if tail >= 2 {
        ctx.wr8(p.wrapping_add(1), (v >> 8) as u8);
    }
    if tail >= 3 {
        ctx.wr8(p.wrapping_add(2), v as u8);
    }
}

/// Guest `0x48c3b0`: `memset(dst, byte, count)`: replicates `byte` into all four lanes and runs
/// [`fill`].
#[port(
    0x48c3b0,
    frame = 0x8,
    abi = "eax=dst:u32, edx=byte:u8, ebx=count:u32",
    check = 0xeac7_3bdb,
    clobbers = "edx, eflags"
)]
pub fn memset(ctx: &mut Ctx, dst: u32, byte: u8, count: u32) {
    fill(ctx, dst, u32::from(byte) * 0x0101_0101, count);
}

/// The digit table of [`utoa`] (36 bytes, `0-9a-z`; in BEGTEXT, read from the exe at start-up).
pub(crate) const UTOA_DIGITS: u32 = 0x0048_c31c;

/// Guest `0x48c341`: writes `value` in `radix` (digits `0-9a-z`, from a table in the code
/// segment) to `buf`, terminated by a zero byte. Returns `buf`. A radix of 0 is a divide error.
#[port(
    0x48c341,
    abi = "eax=value:u32, edx=buf:u32, ebx=radix:u32 -> eax",
    check = 0x9bf0_198a,
    clobbers = "edx, ebx, eflags"
)]
pub fn utoa(ctx: &mut Ctx, value: u32, buf: u32, radix: u32) -> u32 {
    utoa_with(ctx, UTOA_DIGITS, value, buf, radix)
}

/// [`utoa`] with the digit table at `table` (the runtime has two copies of the routine, each
/// with its own table).
pub fn utoa_with(ctx: &mut Ctx, table: u32, value: u32, buf: u32, radix: u32) -> u32 {
    let mut digits = Vec::new();
    let mut v = value;
    loop {
        digits.push(ctx.rd8(table + v % radix));
        v /= radix;
        if v == 0 {
            break;
        }
    }
    let mut p = buf;
    for d in digits.iter().rev() {
        ctx.wr8(p, *d);
        p = p.wrapping_add(1);
    }
    ctx.wr8(p, 0);
    buf
}

/// Guest `0x48c38b`: `itoa(value, buf, radix)`: [`utoa`], with a leading `-` for a negative
/// value in radix 10. Returns `buf`.
#[port(
    0x48c38b,
    frame = 0x4,
    abi = "eax=value:u32, edx=buf:u32, ebx=radix:u32 -> eax",
    check = 0x3240_f721,
    clobbers = "edx, ebx, eflags"
)]
pub fn itoa(ctx: &mut Ctx, value: u32, buf: u32, radix: u32) -> u32 {
    let (mut v, mut p) = (value, buf);
    if radix == 10 && (value as i32) < 0 {
        v = value.wrapping_neg();
        ctx.wr8(buf, b'-');
        p = buf.wrapping_add(1);
    }
    utoa(ctx, v, p, radix);
    buf
}

/// Guest `0x48c85f`: the character for the digit `d`: `'0' + d`, moved on into `a-z` above 9
/// (signed compare, so it is exact only for 0..=35).
#[port(0x48c85f, abi = "eax=d:u32 -> eax", check = 0x93c1_f673, clobbers = "eflags")]
pub fn digit_char(_ctx: &mut Ctx, d: u32) -> u32 {
    let c = d.wrapping_add(0x30);
    if (c as i32) > 0x39 { c.wrapping_add(0x27) } else { c }
}

fn lower_ascii(c: u8) -> u8 {
    if (0x41..=0x5a).contains(&c) { c + 0x20 } else { c }
}

/// Guest `0x48cf55`: `strnicmp`: compares at most `n` bytes ignoring ASCII case, stopping at the
/// terminator. Returns the difference of the first differing lowercase bytes.
#[port(0x48cf55, abi = "eax=a:u32, edx=b:u32, ebx=n:u32 -> eax", check = 0xca33_f3cc, clobbers = "edx, ebx, eflags")]
pub fn strnicmp(ctx: &mut Ctx, a: u32, b: u32, n: u32) -> i32 {
    let (mut pa, mut pb, mut left) = (a, b, n);
    while left != 0 {
        let x = lower_ascii(ctx.rd8(pa));
        let y = lower_ascii(ctx.rd8(pb));
        if x != y {
            return i32::from(x) - i32::from(y);
        }
        if y == 0 {
            return 0;
        }
        pa = pa.wrapping_add(1);
        pb = pb.wrapping_add(1);
        left -= 1;
    }
    0
}

/// Guest `0x48d39f`: `strncmp`: compares at most `n` bytes, stopping at the terminator.
#[port(0x48d39f, abi = "eax=a:u32, edx=b:u32, ebx=n:u32 -> eax", check = 0x012f_ef7b, clobbers = "edx, ebx, eflags")]
pub fn strncmp(ctx: &mut Ctx, a: u32, b: u32, n: u32) -> i32 {
    let (mut pa, mut pb, mut left) = (a, b, n);
    while left != 0 {
        let x = ctx.rd8(pa);
        let y = ctx.rd8(pb);
        if x != y {
            return i32::from(x) - i32::from(y);
        }
        if x == 0 {
            return 0;
        }
        pa = pa.wrapping_add(1);
        pb = pb.wrapping_add(1);
        left -= 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use rl_mem::Flat;

    fn backend() -> FlatBackend {
        let mut m = Flat::new();
        for c in 0..256u32 {
            let mut f = 0u8;
            if c == 32 || (9..=13).contains(&c) {
                f |= SPACE;
            }
            if (0x30..=0x39).contains(&c) {
                f |= DIGIT;
            }
            m.wr8(CTYPE + c + 1, f);
        }
        FlatBackend::new(m)
    }

    fn put(ctx: &mut Ctx, at: u32, s: &str) {
        for (i, b) in s.bytes().chain([0]).enumerate() {
            ctx.wr8(at + i as u32, b);
        }
    }

    #[test]
    fn atoi_cases() {
        let mut b = backend();
        let mut ctx = b.ctx();
        for (s, v) in [("  42x", 42i32), ("-17", -17), ("+8", 8), ("abc", 0), ("\t- 5", 0), ("4294967297", 1)] {
            put(&mut ctx, 0x530000, s);
            assert_eq!(atoi(&mut ctx, 0x530000) as i32, v, "{s}");
        }
    }

    #[test]
    fn strcmp_orders_like_bytes() {
        let mut b = backend();
        let mut ctx = b.ctx();
        for (x, y) in [
            ("abc", "abc"),
            ("abc", "abd"),
            ("abd", "abc"),
            ("", "a"),
            ("abcdefghijklmnop", "abcdefghijklmnoq"),
            ("abcd", "abcde"),
            ("abcde", "abcd"),
        ] {
            put(&mut ctx, 0x530000, x);
            put(&mut ctx, 0x531000, y);
            let want = match x.cmp(y) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                _ => 1,
            };
            assert_eq!(strcmp(&mut ctx, 0x530000, 0x531000), want, "{x} {y}");
        }
    }

    #[test]
    fn stricmp_and_strncpy() {
        let mut b = backend();
        let mut ctx = b.ctx();
        put(&mut ctx, 0x530000, "HeLLo");
        put(&mut ctx, 0x531000, "hellp");
        assert_eq!(stricmp(&mut ctx, 0x530000, 0x531000), -1);
        put(&mut ctx, 0x531000, "hello");
        assert_eq!(stricmp(&mut ctx, 0x530000, 0x531000), 0);
        ctx.wr_bytes(0x532000, &[0xff; 8]);
        assert_eq!(strncpy(&mut ctx, 0x532000, 0x530000, 7), 0x532000);
        let mut out = [0u8; 8];
        ctx.rd_bytes(0x532000, &mut out);
        assert_eq!(&out, b"HeLLo\0\0\xff");
        assert_eq!(tolower(&mut ctx, 0x41), 0x61);
        assert_eq!(tolower(&mut ctx, 0x5b), 0x5b);
    }

    #[test]
    fn fill_aligns_and_replicates() {
        let mut b = backend();
        let mut ctx = b.ctx();
        ctx.wr_bytes(0x533000, &[0; 32]);
        fill(&mut ctx, 0x533001, 0x7777_7777, 13);
        let mut out = [0u8; 32];
        ctx.rd_bytes(0x533000, &mut out);
        assert_eq!(out[0], 0);
        assert!(out[1..14].iter().all(|&x| x == 0x77));
        assert_eq!(out[14], 0);
    }
    #[test]
    fn utoa_memset_digits_and_compares() {
        let mut b = backend();
        let mut ctx = b.ctx();
        for (i, d) in b"0123456789abcdefghijklmnopqrstuvwxyz".iter().enumerate() {
            ctx.wr8(0x0048_c31c + i as u32, *d);
        }
        assert_eq!(utoa(&mut ctx, 255, 0x534000, 16), 0x534000);
        assert_eq!(ctx.rd8(0x534000), b'f');
        assert_eq!(ctx.rd8(0x534001), b'f');
        assert_eq!(ctx.rd8(0x534002), 0);
        utoa(&mut ctx, 0, 0x534010, 10);
        assert_eq!((ctx.rd8(0x534010), ctx.rd8(0x534011)), (b'0', 0));
        memset(&mut ctx, 0x534100, 0xab, 7);
        assert_eq!((ctx.rd8(0x534100), ctx.rd8(0x534106), ctx.rd8(0x534107)), (0xab, 0xab, 0));
        assert_eq!(digit_char(&mut ctx, 5), b'5' as u32);
        assert_eq!(digit_char(&mut ctx, 11), b'b' as u32);
        put(&mut ctx, 0x535000, "ABCd");
        put(&mut ctx, 0x535100, "abcD!");
        assert_eq!(strnicmp(&mut ctx, 0x535000, 0x535100, 0), 0);
        assert_eq!(strnicmp(&mut ctx, 0x535000, 0x535100, 9), -(b'!' as i32));
        assert_eq!(strnicmp(&mut ctx, 0x535000, 0x535100, 4), 0);
        assert_eq!(strncmp(&mut ctx, 0x535000, 0x535100, 4), -32);
        assert_eq!(strncmp(&mut ctx, 0x535000, 0x535000, 9), 0);
        assert_eq!(strncmp(&mut ctx, 0x535000, 0x535100, 0), 0);
    }
}
