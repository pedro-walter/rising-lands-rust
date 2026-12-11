//! Floating-point numbers to and from text: `printf`'s `%e`, `%f` and `%g` ([`format_float`]) and
//! `strtod` ([`strtod`]). Digits go through 64-bit integers below 10^17 and powers of ten in
//! doubles ([`scale`]), so the last digits of large and small numbers are not exact.

use crate::port::{Ctx, F80, Mem, port};
use rl_mem::x86::edx_eax;
use rl_mem::x87::{Mode, Rel};

use super::fdiv::fdiv_f64;
use super::io::set_erange;
use super::string::memset;
use super::x87::{SOFT_FPATAN_FLAG, chop, compare_f64, floor, frexp, halves, joined, log10, modf, rd_f64, wr_f64};

/// The texts `inf` and `nan`, NUL-terminated.
const INF_TEXT: u32 = 0x0049_58d4;
const NAN_TEXT: u32 = 0x0049_58d8;
/// Doubles: infinity (three places), minus infinity, the greatest and the least.
const INFINITY: u32 = 0x0049_5b48;
const PLUS_INFINITY: u32 = 0x0049_5b28;
const MINUS_INFINITY: u32 = 0x0049_5b30;
const GREATEST: u32 = 0x0049_5b38;
const LEAST: u32 = 0x0049_5b40;
/// Powers of ten: an exponent (a word) and the double, for 216, 108, 54, 27, 14, 8, 4, 1.
const POWERS: u32 = 0x0049_5b6c;
/// The greatest decimal exponent.
const MAX_EXPONENT: i32 = 0x134;

/// The selector in DS.
const DATA_SEGMENT: u32 = 0x10;

// A conversion of `printf`.
const PRECISION: u32 = 0x8;
const FLAGS: u32 = 0x14;
const LETTER: u32 = 0x15;
const FILL: u32 = 0x16;

/// Not zero, as the original tests a double's two halves.
fn nonzero(v: f64) -> bool {
    v.to_bits() << 1 != 0
}

fn mode(ctx: &Ctx) -> Mode {
    ctx.fpu().round().mode
}

/// Guest `0x490208`: the double `hi`:`lo` as a float: rounded to nearest, ties up; too small 0, too
/// large (or a NaN) infinity.
#[port(0x490208, abi = "eax=lo:u32, edx=hi:u32 -> eax", check = 0x7acd_a5c6, clobbers = "edx, eflags")]
pub fn to_float(_ctx: &mut Ctx, lo: u32, hi: u32) -> u32 {
    if hi & 0x7ff0_0000 == 0 {
        return 0;
    }
    let sign = hi & 0x8000_0000;
    let v = (edx_eax(hi, lo) << 1).wrapping_add(0x2000_0000);
    match (v >> 32) as u32 {
        0 | 0x8fe0_0000.. => sign | 0x7f80_0000,
        ..0x7020_0000 => 0,
        _ => sign | ((v.wrapping_sub(0x7000_0000 << 32) << 2) >> 32) as u32,
    }
}

/// Guest `0x490254`: `printf`'s conversion of the double at `*ap` (which moves past it) by the
/// conversion record at `spec`, whose letter is one of `eEfFgG` (nothing happens for another).
/// Returns the text, somewhere in `buf` (0x28 bytes), as a far pointer in EDX:EAX.
#[port(
    0x490254,
    frame = 0x18,
    abi = "eax=buf:u32, edx=ap:u32, ebx=spec:u32 -> eax, edx",
    check = 0xdb9f_396a,
    clobbers = "ebx, eflags"
)]
pub fn format_float(ctx: &mut Ctx, buf: u32, ap: u32, spec: u32) -> (u32, u32) {
    const WIDTH: u32 = 0x27;
    ctx.wr32(spec + 0xc, 0);
    let letter = ctx.rd8(spec + LETTER);
    let (mark, whole) = match letter {
        b'E' | b'e' => (letter, 1),
        b'F' | b'f' => (letter, 0),
        b'G' | b'g' => {
            if ctx.rd32(spec + PRECISION) == 0 {
                ctx.wr32(spec + PRECISION, 1);
            }
            (letter - 2, 1)
        }
        _ => return (buf, DATA_SEGMENT),
    };
    let next = ctx.rd32(ap).wrapping_add(8);
    ctx.wr32(ap, next);
    let x = ctx.sp().wrapping_sub(0x18);
    for k in [0, 4] {
        let v = ctx.rd32(next.wrapping_sub(8).wrapping_add(k));
        ctx.wr32(x + k, v);
    }
    if ctx.rd32(spec + PRECISION) == u32::MAX {
        ctx.wr32(spec + PRECISION, 6);
    }
    let precision = ctx.rd32(spec + PRECISION);
    push_args(ctx, 0x18, &[WIDTH, whole, 3, mark.into(), (letter & 0x5f).into()], |ctx| {
        convert(ctx, buf, x, precision as i32, 0);
    });
    if ctx.rd8(buf) == b'*' {
        ctx.wr8(spec + FILL, b'*');
    }
    ctx.wr8(buf.wrapping_add(WIDTH), 0);
    let mut text = buf;
    while ctx.rd8(text) == b' ' {
        text = text.wrapping_add(1);
    }
    trim(ctx, text, spec);
    ctx.wr32(spec + PRECISION, u32::MAX);
    (text, DATA_SEGMENT)
}

/// Guest `0x490338`: takes the point that ends a number's digits out of `text` (and, for `%g`, the
/// zeros before), unless the conversion at `spec` has the flag `#`.
#[port(0x490338, frame = 0x4, abi = "eax=text:u32, edx=spec:u32", check = 0x3bd6_67ac, clobbers = "eax, edx, eflags")]
pub fn trim(ctx: &mut Ctx, text: u32, spec: u32) {
    if ctx.rd8(spec + FLAGS) & 1 != 0 {
        return;
    }
    let mut from = text;
    while !matches!(ctx.rd8(from), 0 | b'e' | b'E') {
        from = from.wrapping_add(1);
    }
    let mut to = from.wrapping_sub(1);
    if matches!(ctx.rd8(spec + LETTER), b'G' | b'g') {
        while ctx.rd8(to) == b'0' {
            to = to.wrapping_sub(1);
        }
    }
    if ctx.rd8(to) != b'.' {
        to = to.wrapping_add(1);
    }
    loop {
        let c = ctx.rd8(from);
        ctx.wr8(to, c);
        if c == 0 {
            return;
        }
        from = from.wrapping_add(1);
        to = to.wrapping_add(1);
    }
}

/// Guest `0x490397`: [`strtod`] of `text`, stored at `out`: what `scanf` reads numbers with.
#[port(0x490397, frame = 0x4, abi = "eax=text:u32, edx=out:u32", check = 0x738f_702a, clobbers = "eax, edx, eflags")]
pub fn read_float(ctx: &mut Ctx, text: u32, out: u32) {
    let v = strtod(ctx, text, 0);
    let v = v.to_f64_mode(mode(ctx));
    wr_f64(ctx, out, v);
}

/// Guest `0x491549`: writes the exponent `exp` at `p`: a sign and `digits` digits (0: two, or the
/// three it needs). Returns the number of characters; when that is above `room`, or the digits
/// are too few, nothing is written.
#[port(
    0x491549,
    frame = 0x10,
    abi = "eax=p:u32, edx=exp:i32, ebx=digits:i32, ecx=room:i32 -> eax",
    check = 0xf5da_f972,
    clobbers = "ebx, ecx, edx, eflags"
)]
pub fn write_exponent(ctx: &mut Ctx, p: u32, exp: i32, digits: i32, room: i32) -> u32 {
    let mut v = exp.wrapping_abs();
    let (mut unit, needed) = match v {
        100.. => (100, 3),
        10..100 => (10, 2),
        _ => (1, 1),
    };
    let digits = match digits {
        0 => needed.max(2),
        n => n,
    };
    let length = digits.wrapping_add(1);
    if length > room {
        return length as u32;
    }
    if needed > digits {
        return (needed + 1) as u32;
    }
    ctx.wr8(p, if exp < 0 { b'-' } else { b'+' });
    let mut p = p.wrapping_add(1);
    for _ in needed..digits {
        ctx.wr8(p, b'0');
        p = p.wrapping_add(1);
    }
    while unit != 0 {
        ctx.wr8(p, ((v / unit) as u8).wrapping_add(b'0'));
        p = p.wrapping_add(1);
        v %= unit;
        unit /= 10;
    }
    length as u32
}

/// Guest `0x4915ec`: writes at `p` the digits at `digits` (NUL-terminated, zeros after them) with
/// `whole` of them before the point (negative: that many zeros after it first) and `decimals`
/// after. Returns the end.
#[port(
    0x4915ec,
    frame = 0x4,
    abi = "eax=p:u32, edx=digits:u32, ebx=whole:i32, ecx=decimals:i32 -> eax",
    check = 0x92d4_2b1e,
    clobbers = "ebx, ecx, edx, eflags"
)]
pub fn write_digits(ctx: &mut Ctx, p: u32, digits: u32, whole: i32, decimals: i32) -> u32 {
    let (mut p, mut digits) = (p, digits);
    let mut put = |ctx: &mut Ctx, c: u8| {
        ctx.wr8(p, c);
        p = p.wrapping_add(1);
        p
    };
    if decimals == 0 && whole <= 0 {
        put(ctx, b'0');
        return put(ctx, b'.');
    }
    let mut digit = |ctx: &mut Ctx| {
        let c = ctx.rd8(digits);
        if c == 0 {
            return b'0';
        }
        digits = digits.wrapping_add(1);
        c
    };
    for _ in 0..whole {
        let c = digit(ctx);
        put(ctx, c);
    }
    let mut end = put(ctx, b'.');
    for k in 0..decimals {
        let c = if whole < 0 && k < whole.wrapping_neg() { b'0' } else { digit(ctx) };
        end = put(ctx, c);
    }
    end
}

/// Guest `0x49164f`: moves the `len` characters at `buf` right to fill `width`, with spaces before
/// them, and one zero before a number that starts with its point.
#[port(
    0x49164f,
    frame = 0x18,
    abi = "eax=buf:u32, edx=len:u32, ebx=width:u32",
    check = 0xbe23_9779,
    clobbers = "eax, ebx, edx, eflags"
)]
pub fn align_right(ctx: &mut Ctx, buf: u32, len: u32, width: u32) {
    if len == width {
        return;
    }
    let second = ctx.rd8(buf.wrapping_add(1));
    let (mut from, mut to, mut left) = (buf.wrapping_add(len), buf.wrapping_add(width), width);
    loop {
        (from, to, left) = (from.wrapping_sub(1), to.wrapping_sub(1), left.wrapping_sub(1));
        let c = ctx.rd8(from);
        ctx.wr8(to, c);
        if from == buf {
            break;
        }
    }
    let first = ctx.rd8(buf);
    if first == b'.' {
        left = left.wrapping_sub(1);
        ctx.wr8(buf.wrapping_add(left), b'0');
    } else if matches!(first, b'+' | b'-') && second == b'.' {
        ctx.wr8(buf.wrapping_add(left), b'0');
        left = left.wrapping_sub(1);
        let sign = ctx.rd8(buf);
        ctx.wr8(buf.wrapping_add(left), sign);
    }
    memset(ctx, buf, b' ', left);
}

/// Guest `0x4916c0`: the double at `x` as text at `buf`, `width` characters, aligned right (stars
/// when it does not fit). `letter`: `E`, `F` or `G`; `mark` the exponent's letter (0: none),
/// `exp_digits` its digits ([`write_exponent`]); `precision` digits after the point and `whole`
/// before it (for `F`: the power of ten it is multiplied by); `plus`: a sign even for a positive.
///
/// Its stack arguments are, in order, `width`, `whole`, `exp_digits`, `mark` and `letter`: read
/// where they are needed, as the original does.
#[port(
    0x4916c0,
    frame = 0x4c,
    abi = "eax=buf:u32, edx=x:u32, ebx=precision:i32, ecx=plus:u8",
    pop = 20,
    check = 0xd370_69c2,
    clobbers = "eax, ebx, ecx, edx, eflags"
)]
pub fn convert(ctx: &mut Ctx, buf: u32, x: u32, precision: i32, plus: u8) {
    let args = ctx.sp().wrapping_add(4);
    let width = ctx.rd32(args) as i32;
    let digits = ctx.sp().wrapping_sub(0x4c);
    let (exp_at, sign_at) = (digits + 0x24, digits + 0x28);
    let (lo, hi) = (ctx.rd32(x), ctx.rd32(x.wrapping_add(4)));
    if special_text(ctx, lo, hi, digits) != 0 {
        let mut len = 0;
        loop {
            let c = ctx.rd8(digits + len);
            if c == 0 {
                break;
            }
            if (len as i32) < width {
                ctx.wr8(buf.wrapping_add(len), c);
            }
            len += 1;
        }
        return fit(ctx, buf, len as i32, width);
    }
    let mut v = joined(lo, hi);
    let letter = ctx.rd8(args + 0x10);
    let (mut precision, mut form) = (precision, letter);
    // 0 for a `G` that turns out an `F`.
    let mut no_whole = false;
    if letter == b'G' {
        form = b'F';
        if nonzero(v) {
            let a = F80::from_f64(v).abs().to_f64_mode(mode(ctx));
            let (_, l) = log10(ctx, 0, F80::from_f64(a));
            let l = l.to_f64_mode(mode(ctx));
            let (lo, hi) = halves(l);
            let exp = floor(ctx, lo, hi);
            let exp = chop(ctx, exp).to_i32(mode(ctx));
            if exp < -4 || precision <= exp {
                form = b'E';
            } else {
                let below_one = compare_f64(ctx, 0.0, l) == Rel::Greater;
                let exp = if below_one { exp } else { exp.wrapping_add(1) };
                precision = precision.wrapping_sub(exp);
                if exp < 0 {
                    precision = precision.wrapping_sub(1);
                }
                no_whole = true;
            }
        } else {
            no_whole = true;
        }
    }
    let whole = |ctx: &Ctx| if no_whole { 0 } else { ctx.rd32(args + 4) as i32 };
    if form == b'E' && cannot_show(precision, whole(ctx)) {
        return memset(ctx, buf, b'*', width as u32);
    }
    let mut count = precision;
    if letter == b'E' {
        match whole(ctx) {
            1.. => count = precision.wrapping_add(1),
            0 => {}
            n => count = n.wrapping_add(precision),
        }
    }
    let shift = if nonzero(v) && form != b'E' { whole(ctx) } else { 0 };
    if shift != 0 {
        let (lo, hi) = halves(v);
        v = scale(ctx, lo, hi, shift).to_f64_mode(mode(ctx));
    }
    let (lo, hi) = halves(v);
    push_args(ctx, 0x4c, &[lo, hi, count as u32, exp_at, sign_at, form.into(), digits], to_digits);
    let mut p = buf;
    let sign = if ctx.rd32(sign_at) != 0 { b'-' } else { b'+' };
    if sign == b'-' || plus != 0 {
        ctx.wr8(buf, sign);
        p = p.wrapping_add(1);
    }
    let mut exp = ctx.rd32(exp_at) as i32;
    let mut len;
    if form == b'E' {
        let whole = whole(ctx);
        let (exp_digits, mark) = (ctx.rd32(args + 8) as i32, ctx.rd8(args + 0xc));
        p = write_digits(ctx, p, digits, whole, count.wrapping_sub(whole));
        len = p.wrapping_sub(buf) as i32;
        if mark != 0 && len < width {
            ctx.wr8(p, mark);
            p = p.wrapping_add(1);
            len += 1;
        }
        if nonzero(v) {
            exp = exp.wrapping_sub(whole);
        }
        let room = width.wrapping_sub(len);
        len = len.wrapping_add(write_exponent(ctx, p, exp, exp_digits, room) as i32);
    } else {
        let signs = p.wrapping_sub(buf) as i32;
        if width < signs.wrapping_add(exp.wrapping_add(1).wrapping_add(count)) {
            len = width.wrapping_add(1);
        } else {
            len = write_digits(ctx, p, digits, exp, count).wrapping_sub(buf) as i32;
        }
    }
    fit(ctx, buf, len, width);
}

/// Calls `f` with `args` on the stack below the `frame` of the port that does it, for a port that
/// reads them there.
fn push_args<R>(ctx: &mut Ctx, frame: u32, args: &[u32], f: impl FnOnce(&mut Ctx) -> R) -> R {
    ctx.with_stack(frame + 4 * args.len() as u32 + 4, |ctx, base| {
        for (k, v) in (1..).zip(args) {
            ctx.wr32(base + 4 * k, *v);
        }
        f(ctx)
    })
}

/// Are `precision` digits after the point too few for [`convert`] to show a number in the `E` form
/// with `whole` before it?
fn cannot_show(precision: i32, whole: i32) -> bool {
    precision.wrapping_neg() >= whole || precision.wrapping_add(2) <= whole
}

/// The end of [`convert`]: `len` characters are written.
fn fit(ctx: &mut Ctx, buf: u32, len: i32, width: i32) {
    if len > width {
        memset(ctx, buf, b'*', width as u32);
    } else {
        align_right(ctx, buf, len as u32, width as u32);
    }
}

/// Guest `0x49190f`: `strtod`: the number at `text`, in ST(0); where it ends stored at `end` (unless
/// null). 17 digits count. Too large: infinity, and too small: 0, both with `errno` 0xe.
#[port(
    0x49190f,
    frame = 0x40,
    abi = "eax=text:u32, edx=end:u32 -> st0",
    check = 0x43d4_36ea,
    clobbers = "eax, edx, eflags"
)]
pub fn strtod(ctx: &mut Ctx, text: u32, end: u32) -> F80 {
    const DIGITS: usize = 17;
    let frame = ctx.sp().wrapping_sub(0x40);
    let (digits, value) = (frame + 4, frame + 0x18);
    let mut p = text;
    while matches!(ctx.rd8(p), b' ' | 9..=0xd) {
        p = p.wrapping_add(1);
    }
    let negative = ctx.rd8(p) == b'-';
    if negative || ctx.rd8(p) == b'+' {
        p = p.wrapping_add(1);
    }
    // The first 17 digits from the first that is not 0, how many there are, and how many of them
    // all are after the point.
    let (mut kept, mut count, mut decimals) = (Vec::new(), 0i32, 0i32);
    let (mut point, mut any, mut started) = (false, false, false);
    let mut c;
    loop {
        c = ctx.rd8(p);
        p = p.wrapping_add(1);
        match c {
            b'.' if !point => point = true,
            b'0'..=b'9' => {
                any = true;
                decimals += i32::from(point);
                started |= c != b'0';
                if started {
                    if kept.len() < DIGITS {
                        kept.push(c);
                    }
                    count += 1;
                }
            }
            _ => break,
        }
    }
    // `p` is past the character that ended them.
    let (mut exp, mut stop) = (0i32, text);
    if any {
        stop = p.wrapping_sub(1);
        if matches!(c, b'e' | b'E') {
            let sign = ctx.rd8(p);
            let mut q = if matches!(sign, b'+' | b'-') { p.wrapping_add(1) } else { p };
            let mut some = false;
            loop {
                let c = ctx.rd8(q);
                if !c.is_ascii_digit() {
                    break;
                }
                if exp < 1000 {
                    exp = exp * 10 + i32::from(c - b'0');
                }
                some = true;
                q = q.wrapping_add(1);
            }
            if sign == b'-' {
                exp = -exp;
            }
            if some {
                stop = q;
            }
        }
    }
    exp -= decimals;
    exp += (count - DIGITS as i32).max(0);
    while kept.last() == Some(&b'0') {
        exp += 1;
        kept.pop();
    }
    let mut v = 0.0;
    if !kept.is_empty() {
        let top = exp + kept.len() as i32 - 1;
        kept.push(0);
        ctx.wr_bytes(digits, &kept);
        from_digits(ctx, digits, value);
        if top > MAX_EXPONENT {
            set_erange(ctx);
            v = rd_f64(ctx, INFINITY);
        } else if top < -MAX_EXPONENT {
            set_erange(ctx);
        } else {
            v = rd_f64(ctx, value);
            if exp != 0 {
                let (lo, hi) = halves(v);
                v = scale(ctx, lo, hi, exp).to_f64_mode(mode(ctx));
            }
        }
        // Too small: 0 whatever the sign.
        if negative && top >= -MAX_EXPONENT {
            v = -v;
        }
    }
    if end != 0 {
        ctx.wr32(end, stop);
    }
    F80::from_f64(v)
}

/// Guest `0x492525`: writes `inf` or `nan` (after a `-`) at `at` when the double `lo`, `hi` is an
/// infinity or a NaN. Returns whether it is.
#[port(
    0x492525,
    frame = 0x10,
    abi = "stack0=lo:u32, stack1=hi:u32, stack2=at:u32 -> eax",
    pop = 12,
    check = 0x2b71_c6a2,
    clobbers = "eflags"
)]
pub fn special_text(ctx: &mut Ctx, lo: u32, hi: u32, at: u32) -> u32 {
    if hi & 0x7ff0_0000 != 0x7ff0_0000 {
        return 0;
    }
    let mut at = at;
    if hi & 0x8000_0000 != 0 {
        ctx.wr8(at, b'-');
        at = at.wrapping_add(1);
    }
    let text = ctx.rd32(if hi & 0xf_ffff == 0 && lo == 0 { INF_TEXT } else { NAN_TEXT });
    ctx.wr32(at, text);
    1
}

/// Guest `0x492663`: the double `lo`, `hi` times 10^(`n` - `exp`), rounded to a 64-bit integer at
/// `out`. Returns [`digits_off`] of it for `n`.
#[port(
    0x492663,
    frame = 0x14,
    abi = "eax=exp:i32, stack0=lo:u32, stack1=hi:u32, stack2=n:i32, stack3=out:u32 -> eax",
    pop = 16,
    check = 0x3045_1437,
    clobbers = "eflags"
)]
pub fn scaled_integer(ctx: &mut Ctx, exp: i32, lo: u32, hi: u32, n: i32, out: u32) -> u32 {
    let x = ctx.sp().wrapping_add(4);
    if exp != n {
        let v = scale(ctx, lo, hi, n.wrapping_sub(exp)).to_f64_mode(mode(ctx));
        wr_f64(ctx, x, v);
    }
    to_integer(ctx, x, out);
    digits_off(ctx, n as u32, out)
}

/// Guest `0x4926a4`: the double `lo`, `hi` times 10^`n`, in ST(0) (a double). An infinity counts as
/// the greatest double, and so does a NaN.
#[port(
    0x4926a4,
    frame = 0x1c,
    abi = "stack0=lo:u32, stack1=hi:u32, stack2=n:i32 -> st0",
    pop = 12,
    check = 0x2d89_b434,
    clobbers = "eflags"
)]
pub fn scale(ctx: &mut Ctx, lo: u32, hi: u32, n: i32) -> F80 {
    let mut x = joined(lo, hi);
    for (infinity, limit) in [(PLUS_INFINITY, GREATEST), (MINUS_INFINITY, LEAST)] {
        let infinity = rd_f64(ctx, infinity);
        if matches!(compare_f64(ctx, x, infinity), Rel::Equal | Rel::Unordered) {
            x = rd_f64(ctx, limit);
            break;
        }
    }
    let exponent = |ctx: &Ctx, k: u32| i32::from(ctx.rd16(POWERS + 10 * k) as i16);
    let power = |ctx: &Ctx, k: u32| rd_f64(ctx, POWERS + 10 * k + 2);
    let mut left = n.wrapping_abs();
    if left > MAX_EXPONENT {
        let p = power(ctx, 0);
        x = if n < 0 { divide(ctx, x, p) } else { multiply(ctx, x, p) };
        left -= 216;
    }
    let (mut by, mut k) = (1.0, 0);
    loop {
        let e = exponent(ctx, k);
        if left >= e {
            by = multiply(ctx, by, power(ctx, k));
            left -= e;
        }
        if left == 0 {
            break;
        }
        if e != 1 {
            k += 1;
        }
    }
    F80::from_f64(if n < 0 { divide(ctx, x, by) } else { multiply(ctx, x, by) })
}

fn multiply(ctx: &Ctx, a: f64, b: f64) -> f64 {
    let r = ctx.fpu().round();
    F80::from_f64(a).mul(F80::from_f64(b), r).to_f64_mode(r.mode)
}

/// `a` / `b`, in software on an FPU that cannot ([`super::fdiv`]).
fn divide(ctx: &mut Ctx, a: f64, b: f64) -> f64 {
    let (a, d) = (F80::from_f64(a), F80::from_f64(b));
    let mut f = ctx.fpu();
    f.push(a);
    if ctx.rd8(SOFT_FPATAN_FLAG) & 1 == 0 {
        f.divide(0, a, d);
        ctx.set_fpu(&f);
    } else {
        ctx.set_fpu(&f);
        let (lo, hi) = halves(b);
        fdiv_f64(ctx, lo, hi);
    }
    let mut f = ctx.fpu();
    let v = f.pop().to_f64_mode(f.round().mode);
    ctx.set_fpu(&f);
    v
}

/// Guest `0x4927c1`: the decimal digits of the double `lo`, `hi`, as text at `buf`: `count` of them,
/// or for `form` `F` that many after the point (17 at most). The power of ten that the digits,
/// taken as a fraction, are multiplied by goes to `exp_at`, and whether the number is negative
/// to `sign_at`. An infinity or a NaN gives [`special_text`].
///
/// Its stack arguments are, in order, `lo`, `hi`, `count`, `exp_at`, `sign_at`, `form` and `buf`:
/// `form` is read for a finite number other than 0 only, as the original does.
#[port(0x4927c1, frame = 0x44, abi = "-> eax", pop = 28, check = 0x7445_7f43, clobbers = "eflags")]
pub fn to_digits(ctx: &mut Ctx) -> u32 {
    let args = ctx.sp().wrapping_add(4);
    let [lo, hi, count, exp_at, sign_at] = [0, 4, 8, 0xc, 0x10].map(|k| ctx.rd32(args + k));
    let (mut count, buf) = (count as i32, ctx.rd32(args + 0x18));
    const F: u32 = b'F' as u32;
    let text = ctx.sp().wrapping_sub(0x44);
    let (integer, whole) = (text + 0x14, text + 0x1c);
    ctx.wr32(sign_at, 0);
    ctx.wr32(exp_at, 0);
    if special_text(ctx, lo, hi, buf) != 0 {
        return buf;
    }
    ctx.wr_bytes(integer, &[0; 8]);
    let mut x = joined(lo, hi);
    if nonzero(x) {
        let form = ctx.rd32(args + 0x14);
        if compare_f64(ctx, 0.0, x) == Rel::Greater {
            x = -x;
            ctx.wr32(sign_at, u32::MAX);
        }
        let (lo, hi) = halves(x);
        frexp(ctx, lo, hi, exp_at);
        // The decimal exponent, about.
        let binary = ctx.rd32(exp_at) as i32;
        let exp = (binary.abs() * 3 + 5) / 10 * binary.signum();
        ctx.wr32(exp_at, exp as u32);
        if form == F {
            count = count.wrapping_add(exp);
        }
        if count >= 0 {
            count = count.min(16);
            // Of a whole number, no more digits than it has (about).
            let rest = modf(ctx, lo, hi, whole).to_f64_mode(Mode::Nearest);
            let mut exact = false;
            if matches!(compare_f64(ctx, 0.0, rest), Rel::Equal | Rel::Unordered) && count > exp {
                count = exp;
                exact = true;
            }
            let off = scaled_integer(ctx, exp, lo, hi, count, integer);
            if off != 0 {
                let exp = exp.wrapping_add(off as i32);
                ctx.wr32(exp_at, exp as u32);
                if form == F || exact {
                    count = count.wrapping_add(off as i32);
                }
                count = count.clamp(1, 16);
                if scaled_integer(ctx, exp, lo, hi, count, integer) as i32 > 0 {
                    count += 1;
                    ctx.wr32(exp_at, exp.wrapping_add(1) as u32);
                }
            }
        }
        if ctx.rd32(integer) == 0 && ctx.rd32(integer + 4) == 0 {
            ctx.wr32(sign_at, 0);
            ctx.wr32(exp_at, 0);
            if form == F {
                count = count.wrapping_sub(exp);
            }
        }
    }
    let count = count.clamp(1, 17);
    decimal(ctx, integer, text, count);
    for k in 0.. {
        let c = ctx.rd8(text + k);
        ctx.wr8(buf.wrapping_add(k), c);
        if c == 0 {
            break;
        }
    }
    buf
}

/// Guest `0x492a2e`: the decimal digits at `text` (NUL-terminated) as a double at `out`.
#[port(0x492a2e, frame = 0x18, abi = "eax=text:u32, edx=out:u32", check = 0x755b_7b40, clobbers = "eax, edx, eflags")]
pub fn from_digits(ctx: &mut Ctx, text: u32, out: u32) {
    let mut v = 0u64;
    let mut p = text;
    loop {
        let c = ctx.rd8(p);
        if c == 0 {
            break;
        }
        v = v.wrapping_mul(10).wrapping_add(u64::from(c & 0xf));
        p = p.wrapping_add(1);
    }
    let (lo, hi) = integer_to_double(ctx, v as u32, (v >> 32) as u32, 0x4330_0000);
    ctx.wr32(out.wrapping_add(4), hi);
    ctx.wr32(out, lo);
}

/// Guest `0x492a79`: the 64-bit integer `hi`:`lo` as a double in EDX:EAX, rounded to nearest, ties
/// up. `exp`: the exponent of 2^52 in a double's upper half. (A number that rounding takes to
/// the next power of two gives half of it.)
#[port(
    0x492a79,
    abi = "eax=lo:u32, edx=hi:u32, edi=exp:u32 -> eax, edx",
    check = 0x8ae6_8f86,
    clobbers = "esi, edi, eflags"
)]
pub fn integer_to_double(_ctx: &mut Ctx, lo: u32, hi: u32, exp: u32) -> (u32, u32) {
    let (mut v, mut exp) = (edx_eax(hi, lo), exp);
    if v == 0 {
        return (0, 0);
    }
    let shift = v.leading_zeros() as i32 - 11;
    exp = exp.wrapping_sub((shift * 0x10_0000) as u32);
    if shift >= 0 {
        v <<= shift;
    } else {
        let half = v >> (-shift - 1) & 1;
        v = (v >> -shift) + half;
    }
    (v as u32, (v >> 32) as u32 & 0xf_ffff | exp)
}

/// The table of [`digits_off`]: 0, the powers of ten from 10^0 to 10^19, and the greatest number,
/// each with its upper half first.
const INTEGER_POWERS: u32 = 0x0049_3428;

/// Guest `0x493423`: the address of the powers of ten that follow its code, in EDI (by way of a
/// call to `0x4934d8`, which takes its return address off the stack).
#[port(0x493423, abi = "-> edi", check = 0x44b8_47fd, clobbers = "eflags")]
pub fn integer_powers(_ctx: &mut Ctx) -> u32 {
    INTEGER_POWERS
}

/// Guest `0x493314`: by how many the decimal digits of the 64-bit integer at `at` are more than
/// `n` (below 0: fewer).
#[port(0x493314, frame = 0x8, abi = "eax=n:u32, edx=at:u32 -> eax", check = 0xd822_274c, clobbers = "edx, eflags")]
pub fn digits_off(ctx: &mut Ctx, n: u32, at: u32) -> u32 {
    let mut p = integer_powers(ctx).wrapping_add(n.wrapping_add(1).wrapping_mul(8));
    let v = edx_eax(ctx.rd32(at.wrapping_add(4)), ctx.rd32(at));
    // The lower half of a power is read only when the upper halves are the same.
    let reaches = |ctx: &Ctx, p: u32| {
        let (high, power_high) = ((v >> 32) as u32, ctx.rd32(p));
        if high != power_high { high > power_high } else { v as u32 >= ctx.rd32(p.wrapping_add(4)) }
    };
    let mut off = 0u32;
    while reaches(ctx, p) {
        p = p.wrapping_add(8);
        off = off.wrapping_add(1);
    }
    loop {
        p = p.wrapping_sub(8);
        if reaches(ctx, p) {
            return off;
        }
        off = off.wrapping_sub(1);
    }
}

/// Guest `0x49334e`: the double at `x` (its sign ignored, if below 2^52) rounded to a 64-bit integer at `out`.
/// A tie goes to even, where only the last 32 of the bits dropped count.
#[port(0x49334e, frame = 0x18, abi = "eax=x:u32, edx=out:u32", check = 0x9d45_1d56, clobbers = "eax, eflags")]
pub fn to_integer(ctx: &mut Ctx, x: u32, out: u32) {
    let bits = edx_eax(ctx.rd32(x.wrapping_add(4)), ctx.rd32(x));
    // The sign is taken as the exponent's top bit.
    let exp = (bits >> 52) as i32 - 0x433;
    let mut v = bits & ((1 << 52) - 1) | 1 << 52;
    if exp >= 0 {
        v = v.checked_shl(exp as u32).unwrap_or(0);
    } else {
        // The bits after the point, and those that were and no longer are there.
        let (mut after, mut lost) = (0u32, 0u32);
        for _ in exp..0 {
            let out = after & 1;
            after = after >> 1 | (v as u32 & 1) << 31;
            v >>= 1;
            lost = lost << 1 | out;
        }
        let up = match after.cmp(&0x8000_0000) {
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => lost != 0 || v & 1 != 0,
            std::cmp::Ordering::Greater => true,
        };
        v += u64::from(up);
    }
    ctx.wr32(out, v as u32);
    ctx.wr32(out.wrapping_add(4), (v >> 32) as u32);
}

/// Guest `0x4933b9`: the last `n` decimal digits of the 64-bit integer at `at`, as text at `buf`.
#[port(
    0x4933b9,
    frame = 0x14,
    abi = "eax=at:u32, edx=buf:u32, ebx=n:i32",
    check = 0x713c_9127,
    clobbers = "eax, edx, eflags"
)]
pub fn decimal(ctx: &mut Ctx, at: u32, buf: u32, n: i32) {
    let mut v = edx_eax(ctx.rd32(at.wrapping_add(4)), ctx.rd32(at));
    ctx.wr8(buf.wrapping_add(n as u32), 0);
    for k in (0..n as u32).rev() {
        ctx.wr8(buf.wrapping_add(k), b'0' + (v % 10) as u8);
        v /= 10;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use crate::port::{Fpu, Regs};

    const BUF: u32 = 0x0060_0000;
    const AP: u32 = 0x0060_0100;
    const ARGS: u32 = 0x0060_0200;
    const SPEC: u32 = 0x0060_0300;
    const TEXT: u32 = 0x0060_0400;

    fn backend() -> FlatBackend {
        let mut b = FlatBackend::default();
        b.fpu = Fpu { cw: 0x127f, ..Fpu::default() };
        let mut ctx = b.ctx();
        crate::crt::matherr::testing::quiet_errors(&mut ctx);
        for (k, e) in (0..).zip([216i32, 108, 54, 27, 14, 8, 4, 1]) {
            ctx.wr16(POWERS + 10 * k, e as u16);
            wr_f64(&mut ctx, POWERS + 10 * k + 2, format!("1e{e}").parse().unwrap());
        }
        let powers = [0].into_iter().chain((0..20).map(|k| 10u64.pow(k))).chain([u64::MAX]);
        for (k, v) in (0..).zip(powers) {
            ctx.wr32(INTEGER_POWERS + 8 * k, (v >> 32) as u32);
            ctx.wr32(INTEGER_POWERS + 8 * k + 4, v as u32);
        }
        for (at, v) in [
            (INFINITY, f64::INFINITY),
            (PLUS_INFINITY, f64::INFINITY),
            (MINUS_INFINITY, f64::NEG_INFINITY),
            (GREATEST, f64::MAX),
            (LEAST, f64::MIN),
            (0x0049_58dc, -1.0),
        ] {
            wr_f64(&mut ctx, at, v);
        }
        ctx.wr_bytes(INF_TEXT, b"inf\0nan\0");
        b
    }

    fn string(ctx: &Ctx, at: u32) -> String {
        (at..).map(|a| ctx.rd8(a)).take_while(|c| *c != 0).map(char::from).collect()
    }

    fn format(v: f64, letter: u8, precision: i32, flags: u8) -> String {
        let mut b = backend();
        let mut ctx = b.ctx();
        wr_f64(&mut ctx, ARGS, v);
        ctx.wr32(AP, ARGS);
        ctx.wr32(SPEC + PRECISION, precision as u32);
        ctx.wr_bytes(SPEC + FLAGS, &[flags, letter]);
        let (text, segment) = format_float(&mut ctx, BUF, AP, SPEC);
        assert_eq!((ctx.rd32(AP), segment), (ARGS + 8, 0x10));
        assert!(ctx.failed().is_none());
        string(&ctx, text)
    }

    #[test]
    fn numbers_as_text() {
        for (v, letter, precision, flags, want) in [
            (1234.5, b'e', -1, 0, "1.234500e+003"),
            (-1234.5, b'E', 2, 0, "-1.23E+003"),
            (0.0, b'e', 3, 0, "0.000e+000"),
            (1e-300, b'e', 0, 0, "1e-300"),
            (1e-300, b'e', 0, 1, "1.e-300"),
            (3.25159265, b'f', -1, 0, "3.251593"),
            (-0.5, b'f', 2, 0, "-0.50"),
            (9.999, b'f', 2, 0, "10.00"),
            (12345.0, b'f', 0, 0, "12345"),
            (0.001, b'F', 2, 0, "0.00"),
            (0.0001, b'g', -1, 0, "0.0001"),
            (0.00001, b'g', -1, 0, "1e-005"),
            (1e10, b'G', -1, 0, "1E+010"),
            (100000.0, b'g', -1, 0, "100000"),
            (0.5, b'g', 0, 0, "0.5"),
            (0.0, b'g', -1, 0, "0"),
            (f64::NEG_INFINITY, b'f', -1, 0, "-inf"),
            (f64::NAN, b'e', -1, 0, "nan"),
        ] {
            assert_eq!(format(v, letter, precision, flags), want, "{v} as %{}", letter as char);
        }
        // Too long for the field.
        assert!(format(1e300, b'f', 2, 0).starts_with("***"));
    }

    #[test]
    fn another_letter_converts_nothing() {
        let mut b = backend();
        let mut ctx = b.ctx();
        ctx.wr8(SPEC + LETTER, b'd');
        assert_eq!(format_float(&mut ctx, BUF, AP, SPEC), (BUF, 0x10));
        assert_eq!(ctx.rd32(AP), 0);
    }

    #[test]
    fn numbers_from_text() {
        for (text, want, end) in [
            ("1", 1.0, 1),
            (" \t-2.5x", -2.5, 6),
            ("+1e3", 1000.0, 4),
            ("12.50e-1", 1.25, 8),
            ("1e", 1.0, 1),
            ("1e+", 1.0, 1),
            ("0.000", 0.0, 5),
            (".", 0.0, 0),
            ("abc", 0.0, 0),
            ("1.2.3", 1.2, 3),
            ("12345678901234567890", 12345678901234567000.0, 20),
            ("1e22", 1e22, 4),
            ("-1e309", f64::NEG_INFINITY, 6),
            ("-1e-400", 0.0, 7),
        ] {
            let mut b = backend();
            let mut ctx = b.ctx();
            ctx.wr_bytes(TEXT, text.as_bytes());
            let v = strtod(&mut ctx, TEXT, AP).to_f64();
            assert_eq!((v.to_bits(), ctx.rd32(AP) - TEXT), (want.to_bits(), end), "{text}");
            read_float(&mut ctx, TEXT, ARGS);
            assert_eq!(rd_f64(&ctx, ARGS).to_bits(), want.to_bits());
            let out_of_range = text.contains("309") || text.contains("400");
            assert_eq!(crate::crt::matherr::testing::errno(&mut ctx), if out_of_range { 0xe } else { 0 });
        }
    }

    #[test]
    fn doubles_to_floats_and_integers() {
        let mut b = backend();
        let mut ctx = b.ctx();
        for v in [1.0, -0.1, 3.5e37, 1e-30, 16777217.0, 1e39, -1e300, f64::INFINITY, 0.0] {
            let (lo, hi) = halves(v);
            assert_eq!(to_float(&mut ctx, lo, hi), (v as f32).to_bits() + u32::from(v == 16777217.0), "{v}");
        }
        let (lo, hi) = halves(-1e-39);
        assert_eq!(to_float(&mut ctx, lo, hi), 0, "a denormal float is 0");
        for v in [0, 1, 10, 1 << 52, (1 << 53) - 1, 1 << 60, 0xffff_ffff_ffff] {
            let (lo, hi) = integer_to_double(&mut ctx, v as u32, (v >> 32) as u32, 0x4330_0000);
            assert_eq!(joined(lo, hi), v as f64);
            wr_f64(&mut ctx, ARGS, v as f64);
            to_integer(&mut ctx, ARGS, TEXT);
            let back = edx_eax(ctx.rd32(TEXT + 4), ctx.rd32(TEXT));
            assert_eq!(back, v.max(u64::from(v == 0)) - u64::from(v == 0));
        }
        for (v, want) in [(0.5, 0), (1.5, 2), (2.5, 2), (2.6, 3), (0.1, 0), (1e15 + 0.5, 1_000_000_000_000_000)] {
            wr_f64(&mut ctx, ARGS, v);
            to_integer(&mut ctx, ARGS, TEXT);
            assert_eq!(edx_eax(ctx.rd32(TEXT + 4), ctx.rd32(TEXT)), want, "{v}");
        }
    }

    #[test]
    fn integers_to_digits() {
        let mut b = backend();
        let mut ctx = b.ctx();
        for (v, n, want, off) in [(123u64, 5, "00123", -2), (98765, 3, "765", 2), (0, 2, "00", -2), (10, 2, "10", 0)] {
            ctx.wr_bytes(ARGS, &v.to_le_bytes());
            decimal(&mut ctx, ARGS, BUF, n);
            assert_eq!(string(&ctx, BUF), want);
            assert_eq!(digits_off(&mut ctx, n as u32, ARGS) as i32, off, "{v}");
        }
    }

    #[test]
    fn exponents() {
        let mut b = backend();
        let mut ctx = b.ctx();
        for (exp, digits, room, length, want) in [
            (5, 3, 9, 4, "+005"),
            (-123, 3, 9, 4, "-123"),
            (7, 0, 9, 3, "+07"),
            (123, 0, 9, 4, "+123"),
            (123, 2, 9, 4, ""),
            (5, 3, 3, 4, ""),
        ] {
            ctx.wr_bytes(BUF, &[0; 8]);
            assert_eq!(write_exponent(&mut ctx, BUF, exp, digits, room), length);
            assert_eq!(string(&ctx, BUF), want, "{exp}");
        }
    }

    /// The stack arguments of [`convert`] through the wrapper.
    #[test]
    fn fields() {
        let mut b = backend();
        let mut ctx = b.ctx();
        let mut field = |v: f64, precision: i32, plus: u32, args: [u32; 5]| {
            wr_f64(&mut ctx, ARGS, v);
            let sp = ctx.sp();
            for (k, a) in (1..).zip(args) {
                ctx.wr32(sp + 4 * k, a);
            }
            ctx.wr_bytes(BUF, &[0; 0x40]);
            let mut regs = Regs { eax: BUF, edx: ARGS, ebx: precision as u32, ecx: plus, esp: sp, ..Regs::default() };
            (crate::port::find(0x4916c0).unwrap().call)(&mut ctx, &mut regs);
            string(&ctx, BUF)
        };
        let (e, f) = (u32::from(b'E'), u32::from(b'F'));
        assert_eq!(field(0.25, 2, 0, [8, 0, 0, 0, f]), "    0.25");
        assert_eq!(field(0.25, 2, 1, [8, 0, 0, 0, f]), "   +0.25");
        assert_eq!(field(0.25, 1, 0, [8, 2, 0, 0, f]), "    25.0", "times 10^2");
        assert_eq!(field(1234.0, 2, 0, [12, 2, 2, 0x65, e]), "    12.3e+02");
        assert_eq!(field(1234.0, 3, 0, [12, 0, 2, 0x65, e]), "   0.123e+04");
        assert_eq!(field(1234.0, 3, 0, [12, 5, 2, 0x65, e]), "************");
        assert_eq!(field(f64::INFINITY, 3, 0, [2, 0, 0, 0, f]), "**");
    }
}
