//! The scanf engine of the C runtime (`0x48d942`) and its conversion routines.
//!
//! They work on a guest stream record (`Stream`): a get and an unget callback (the game's only
//! stream is the string one of its `sscanf`, `0x48c3c8`/`0x48c3f1`), the width left for the
//! current conversion and a flag byte. Variable arguments come through `ap`, the guest address
//! of the `va_list` pointer, which each assigning conversion advances.
//!
//! Far pointers (`F` modifier) are read like near ones: the segment half is ignored, as the flat
//! model makes it irrelevant.

use crate::port::{Ctx, Mem, Regs, port};

use super::string::{DIGIT, SPACE, class, tolower};

/// Offsets in the guest stream record.
const GET: u32 = 0x0;
const UNGET: u32 = 0x4;
const WIDTH: u32 = 0xc;
const FLAGS: u32 = 0x10;

/// Stream flag bits.
const ASSIGN: u8 = 0x01; // the conversion stores its result (no `*`)
const EOF: u8 = 0x02; // input ended
const FAR: u8 = 0x04; // `F`
const NEAR: u8 = 0x08; // `N`
const SHORT: u8 = 0x10; // `h` (fixed-point 16.16 for floats)
const LONG: u8 = 0x20; // `l` or `w`
const LONG_DOUBLE: u8 = 0x40; // `L`
const COLON: u8 = 0x80; // integers may continue after a `:` (never set by the format parser)

/// Bit masks `1 << n` for a character set's bytes, indexed by `c & 7`.
const BITS: u32 = 0x0049_5a1c;
/// The string-to-double routine the float library installs (a guest function pointer).
const STRTOD: u32 = 0x0049_93d0;
/// Guest `0x490208`: rounds the double in `edx:eax` to a float, returned in EAX.
const DOUBLE_TO_FLOAT: u32 = 0x0049_0208;
/// Guest `0x48c3b0`: fills `ebx` bytes at `eax` with `dl` (game region, not ported yet).
const MEMSET: u32 = 0x0048_c3b0;

const NONE: u32 = 0xffff_ffff;

fn flags(ctx: &Ctx, s: u32) -> u8 {
    ctx.rd8(s + FLAGS)
}

fn set_flags(ctx: &mut Ctx, s: u32, f: u8) {
    ctx.wr8(s + FLAGS, f);
}

fn is_space(ctx: &Ctx, c: u32) -> bool {
    class(ctx, c as u8) & SPACE != 0
}

fn is_digit(ctx: &Ctx, c: u32) -> bool {
    class(ctx, c as u8) & DIGIT != 0
}

/// The destination pointer of an assigning conversion: the next variable argument (a far one
/// takes 8 bytes of the list, its offset first).
fn next_arg(ctx: &mut Ctx, s: u32, ap: u32) -> u32 {
    let step = if flags(ctx, s) & FAR != 0 { 8 } else { 4 };
    let p = ctx.rd32(ap).wrapping_add(step);
    ctx.wr32(ap, p);
    ctx.rd32(p.wrapping_sub(step))
}

/// Offset of the read pointer in the string stream of `sscanf`.
const STRING_POS: u32 = 0x8;

/// Guest `0x48c3c8`: the get callback of `sscanf`'s string stream. Returns the next byte and
/// moves past it; at the terminator it sets the end flag and returns -1, staying there.
#[port(0x48c3c8, abi = "eax=s:u32 -> eax", check = 0x5329_cf6c, clobbers = "eflags")]
pub fn string_getc(ctx: &mut Ctx, s: u32) -> u32 {
    let p = ctx.rd32(s + STRING_POS);
    let c = ctx.rd8(p) as u32;
    if c != 0 {
        ctx.wr32(s + STRING_POS, p.wrapping_add(1));
        return c;
    }
    let f = flags(ctx, s) | EOF;
    set_flags(ctx, s, f);
    NONE
}

/// Guest `0x48c3f1`: the unget callback of `sscanf`'s string stream: steps the read pointer back.
#[port(0x48c3f1, abi = "edx=s:u32", check = 0xfbc3_4b39, clobbers = "eflags")]
pub fn string_ungetc(ctx: &mut Ctx, s: u32) {
    let p = ctx.rd32(s + STRING_POS);
    ctx.wr32(s + STRING_POS, p.wrapping_sub(1));
}

/// Guest `0x48d933`: reads the next character through the stream's get callback (-1 at the end).
#[port(0x48d933, frame = 0x4, abi = "eax=s:u32 -> eax", check = 0x49ea_a455, clobbers = "eflags")]
pub fn getc(ctx: &mut Ctx, s: u32) -> u32 {
    let f = ctx.rd32(s + GET);
    ctx.call(f, Regs { eax: s, edx: s, ..Regs::default() }, &[]).eax
}

/// Guest `0x48d93a`: gives `c` back through the stream's unget callback.
#[port(0x48d93a, frame = 0x4, abi = "eax=c:u32, edx=s:u32", check = 0x1bb3_619a, clobbers = "eflags")]
pub fn ungetc(ctx: &mut Ctx, c: u32, s: u32) {
    let f = ctx.rd32(s + UNGET);
    ctx.call(f, Regs { eax: c, ebx: s, edx: s, ..Regs::default() }, &[]);
}

/// Guest `0x48e53e`: takes one from the width left, then reads a character, or returns -1 when
/// the width was already used up or the input has ended.
#[port(0x48e53e, frame = 0x8, abi = "eax=s:u32 -> eax", check = 0xe6e8_b69b, clobbers = "eflags")]
pub fn getc_counted(ctx: &mut Ctx, s: u32) -> u32 {
    let w = ctx.rd32(s + WIDTH);
    ctx.wr32(s + WIDTH, w.wrapping_sub(1));
    if w == 0 {
        return NONE;
    }
    let c = getc(ctx, s);
    if flags(ctx, s) & EOF != 0 { NONE } else { c }
}

/// Guest `0x48db89`: parses the part of a conversion spec after `%` up to the conversion
/// letter: `*`, a decimal width, `N`/`F`, then one of `h`, `l`, `w`, `L`. Sets the stream's
/// flags and width (-1 when none) and returns the address of the conversion letter.
#[port(0x48db89, abi = "eax=fmt:u32, edx=s:u32 -> eax", check = 0xa561_b646, clobbers = "edx, eflags")]
pub fn parse_spec(ctx: &mut Ctx, fmt: u32, s: u32) -> u32 {
    let mut p = fmt;
    let mut f = (flags(ctx, s) | ASSIGN) & (ASSIGN | EOF);
    ctx.wr32(s + WIDTH, NONE);
    if ctx.rd8(p) == b'*' {
        f &= !ASSIGN;
        p = p.wrapping_add(1);
    }
    let mut c = ctx.rd8(p) as u32;
    if is_digit(ctx, c) {
        let mut w: u32 = 0;
        loop {
            w = w.wrapping_mul(10).wrapping_add(c.wrapping_sub(0x30));
            p = p.wrapping_add(1);
            c = ctx.rd8(p) as u32;
            if !is_digit(ctx, c) {
                break;
            }
        }
        ctx.wr32(s + WIDTH, w);
    }
    match ctx.rd8(p) {
        b'N' => {
            f |= NEAR;
            p = p.wrapping_add(1);
        }
        b'F' => {
            f |= FAR;
            p = p.wrapping_add(1);
        }
        _ => {}
    }
    match ctx.rd8(p) {
        b'h' => {
            f |= SHORT;
            p = p.wrapping_add(1);
        }
        b'l' | b'w' => {
            f |= LONG;
            p = p.wrapping_add(1);
        }
        b'L' => {
            f |= LONG_DOUBLE;
            p = p.wrapping_add(1);
        }
        _ => {}
    }
    set_flags(ctx, s, f);
    p
}

/// Guest `0x48dc7e`: skips white space in the input (the first other character is given back
/// unless the input ended) and returns how many characters it skipped.
#[port(0x48dc7e, abi = "eax=s:u32 -> eax", check = 0xcc7a_83b0, clobbers = "ecx, eflags")]
pub fn skip_space(ctx: &mut Ctx, s: u32) -> u32 {
    let mut n: u32 = 0;
    loop {
        let c = getc(ctx, s);
        if !is_space(ctx, c) {
            if flags(ctx, s) & EOF == 0 {
                ungetc(ctx, c, s);
            }
            return n;
        }
        n = n.wrapping_add(1);
    }
}

/// Guest `0x48dcbd`: `%c`. Reads the width (default 1) characters, storing bytes (words with
/// `l`) without a terminator; returns how many it read.
#[port(0x48dcbd, abi = "eax=s:u32, edx=ap:u32 -> eax", check = 0xf6b6_1249, clobbers = "edx, eflags")]
pub fn conv_chars(ctx: &mut Ctx, s: u32, ap: u32) -> u32 {
    let mut dst = if flags(ctx, s) & ASSIGN != 0 { next_arg(ctx, s, ap) } else { 0 };
    let mut left = ctx.rd32(s + WIDTH) as i32;
    if left == -1 {
        left = 1;
    }
    let mut n: u32 = 0;
    while left > 0 {
        let c = getc(ctx, s);
        let f = flags(ctx, s);
        if f & EOF != 0 {
            break;
        }
        n = n.wrapping_add(1);
        left -= 1;
        if f & ASSIGN != 0 {
            if f & LONG != 0 {
                ctx.wr16(dst, c as u16);
                dst = dst.wrapping_add(2);
            } else {
                ctx.wr8(dst, c as u8);
                dst = dst.wrapping_add(1);
            }
        }
    }
    n
}

/// Guest `0x48dd52`: `%s`. Skips white space, then stores characters up to the next white
/// space, the width or the end of the input, and a terminator; bytes, or words with `l`. The
/// count returned includes the skipped white space, and is 0 when the input ended first.
#[port(0x48dd52, abi = "eax=s:u32, edx=ap:u32 -> eax", check = 0x02b6_252d, clobbers = "edx, eflags")]
pub fn conv_string(ctx: &mut Ctx, s: u32, ap: u32) -> u32 {
    let size: u32 = if flags(ctx, s) & LONG != 0 { 2 } else { 1 };
    let mut dst = if flags(ctx, s) & ASSIGN != 0 { next_arg(ctx, s, ap) } else { 0 };
    let mut n: u32 = 0;
    let mut c;
    loop {
        c = getc(ctx, s);
        if !is_space(ctx, c) {
            break;
        }
        n = n.wrapping_add(1);
    }
    if flags(ctx, s) & EOF != 0 {
        n = 0;
    } else {
        // The first character takes one from the width here, the others in `getc_counted`.
        let w = ctx.rd32(s + WIDTH);
        ctx.wr32(s + WIDTH, w.wrapping_sub(1));
        let give_back = w == 0
            || loop {
                n = n.wrapping_add(1);
                if flags(ctx, s) & ASSIGN != 0 {
                    if size == 1 {
                        ctx.wr8(dst, c as u8);
                    } else {
                        ctx.wr16(dst, c as u16);
                    }
                    dst = dst.wrapping_add(size);
                }
                c = getc_counted(ctx, s);
                if c == NONE {
                    break false;
                }
                if is_space(ctx, c) {
                    break true;
                }
            };
        if give_back {
            ungetc(ctx, c, s);
        }
    }
    if flags(ctx, s) & ASSIGN != 0 && (n as i32) > 0 {
        if size == 1 {
            ctx.wr8(dst, 0);
        } else {
            ctx.wr16(dst, 0);
        }
    }
    n
}

/// Guest `0x48de75`: `%n`. Stores the count of characters read so far (a word with `h`).
#[port(0x48de75, abi = "eax=s:u32, edx=ap:u32, ebx=count:u32", check = 0x4e49_43f3, clobbers = "edx, eflags")]
pub fn conv_count(ctx: &mut Ctx, s: u32, ap: u32, count: u32) {
    if flags(ctx, s) & ASSIGN == 0 {
        return;
    }
    let dst = next_arg(ctx, s, ap);
    if flags(ctx, s) & SHORT != 0 {
        ctx.wr16(dst, count as u16);
    } else {
        ctx.wr32(dst, count);
    }
}

/// Guest `0x48ded3`: builds the 256-bit character set of a `%[` from `fmt` (just after `[` and
/// any `^`) into the 32 bytes at `set`. The first character is always a member, the set ends at
/// the next `]`; returns the address after the `]` (or after the terminator, when the format
/// ends right away).
#[port(0x48ded3, abi = "eax=fmt:u32, edx=set:u32 -> eax", check = 0x830d_3b0d, clobbers = "edx, eflags")]
pub fn build_set(ctx: &mut Ctx, fmt: u32, set: u32) -> u32 {
    ctx.call(MEMSET, Regs { eax: set, edx: 0, ebx: 0x20, ..Regs::default() }, &[]);
    let mut p = fmt;
    let mut c = ctx.rd8(p) as u32;
    p = p.wrapping_add(1);
    if c == 0 {
        return p;
    }
    loop {
        let at = set.wrapping_add(c >> 3);
        let b = ctx.rd8(at) | ctx.rd8(BITS + (c & 7));
        ctx.wr8(at, b);
        c = ctx.rd8(p) as u32;
        if c == 0 {
            return p;
        }
        p = p.wrapping_add(1);
        if c == b']' as u32 {
            return p;
        }
    }
}

/// Guest `0x48df16`: `%[`. `pfmt` is the address of the format pointer (at the character after
/// `[`), which it moves past the set. Stores the matching bytes (up to the width) and a
/// terminator; returns how many matched.
#[port(
    0x48df16,
    abi = "eax=s:u32, edx=ap:u32, ebx=pfmt:u32 -> eax",
    check = 0x68b8_8b9f,
    clobbers = "edx, ebx, eflags"
)]
pub fn conv_set(ctx: &mut Ctx, s: u32, ap: u32, pfmt: u32) -> u32 {
    // The original keeps the set in its frame: 5 saved registers, then 0x2c bytes of locals.
    ctx.with_stack(0x14 + 0x2c, |ctx, set| {
        let mut fmt = ctx.rd32(pfmt);
        let negate = ctx.rd8(fmt) == b'^';
        if negate {
            fmt = fmt.wrapping_add(1);
            ctx.wr32(pfmt, fmt);
        }
        let fmt = build_set(ctx, ctx.rd32(pfmt), set);
        ctx.wr32(pfmt, fmt);
        let mut dst = if flags(ctx, s) & ASSIGN != 0 { next_arg(ctx, s, ap) } else { 0 };
        let mut left = ctx.rd32(s + WIDTH);
        let mut n: u32 = 0;
        while left != 0 {
            let c = getc(ctx, s);
            if flags(ctx, s) & EOF != 0 {
                break;
            }
            let byte = ctx.rd8(set.wrapping_add(((c as i32) >> 3) as u32));
            let outside = byte & ctx.rd8(BITS + (c & 7)) == 0;
            if outside != negate {
                ungetc(ctx, c, s);
                break;
            }
            n = n.wrapping_add(1);
            left = left.wrapping_sub(1);
            if flags(ctx, s) & ASSIGN != 0 {
                ctx.wr8(dst, c as u8);
                dst = dst.wrapping_add(1);
            }
        }
        if flags(ctx, s) & ASSIGN != 0 && (n as i32) > 0 {
            ctx.wr8(dst, 0);
        }
        n
    })
}

/// Guest `0x48e010`: `%e %f %g %E %G`. Collects the number's text (sign, digits, point,
/// exponent) in a frame buffer and converts it with the float library: a float, a double with
/// `l` or `L`, or with `h` a 16.16 fixed-point value it computes itself (no exponent then).
/// Returns the characters taken (white space included), 0 when no number was read.
#[port(0x48e010, abi = "eax=s:u32, edx=ap:u32 -> eax", check = 0xdfca_62f0, clobbers = "edx, eflags")]
pub fn conv_float(ctx: &mut Ctx, s: u32, ap: u32) -> u32 {
    // 6 saved registers, then 0x6c bytes of locals: the text at +0, the double at +0x50.
    ctx.with_stack(0x18 + 0x6c, |ctx, buf| float_body(ctx, s, ap, buf))
}

fn float_body(ctx: &mut Ctx, s: u32, ap: u32, buf: u32) -> u32 {
    let mut n: u32 = 0;
    let mut skipped: u32 = 0;
    let mut p = buf;
    let mut fixed: u32 = 0; // the dword at +0x68: fraction in the low word, integer part high
    let mut c;
    loop {
        c = getc(ctx, s);
        if !is_space(ctx, c) {
            break;
        }
        skipped = skipped.wrapping_add(1);
    }
    // `true` gives the last character back, `false` ends without (input or width ended).
    let give_back = 'scan: {
        if flags(ctx, s) & EOF != 0 {
            break 'scan false;
        }
        let w = ctx.rd32(s + WIDTH);
        ctx.wr32(s + WIDTH, w.wrapping_sub(1));
        if w == 0 {
            break 'scan true;
        }
        macro_rules! take {
            () => {{
                ctx.wr8(p, c as u8);
                c = getc_counted(ctx, s);
                p = p.wrapping_add(1);
                if c == NONE {
                    break 'scan false;
                }
            }};
        }
        if c == b'+' as u32 || c == b'-' as u32 {
            skipped = skipped.wrapping_add(1);
            take!();
        }
        if !is_digit(ctx, c) && c != b'.' as u32 {
            break 'scan true;
        }
        let mut digits = false;
        if is_digit(ctx, c) {
            digits = true;
            loop {
                ctx.wr8(p, c as u8);
                p = p.wrapping_add(1);
                if flags(ctx, s) & SHORT != 0 {
                    let hi = ((fixed >> 16) as u16).wrapping_mul(10).wrapping_add(c as u16).wrapping_sub(0x30);
                    fixed = (fixed & 0xffff) | (hi as u32) << 16;
                }
                n = n.wrapping_add(1);
                c = getc_counted(ctx, s);
                if c == NONE {
                    break 'scan false;
                }
                if !is_digit(ctx, c) {
                    break;
                }
            }
        }
        if c == b'.' as u32 {
            take!();
            if !digits && !is_digit(ctx, c) {
                break 'scan true;
            }
            n = n.wrapping_add(1);
            while is_digit(ctx, c) {
                n = n.wrapping_add(1);
                ctx.wr8(p, c as u8);
                c = getc_counted(ctx, s);
                p = p.wrapping_add(1);
                if c == NONE {
                    break;
                }
            }
            if flags(ctx, s) & SHORT != 0 {
                // The fraction digits from the last one back, each divided in: 0.d1d2.. * 65536.
                let mut t: u32 = 0;
                let mut q = p;
                loop {
                    q = q.wrapping_sub(1);
                    let d = ctx.rd8(q);
                    if d == b'.' {
                        break;
                    }
                    t = (t & 0xff00_ffff) | (d.wrapping_sub(0x30) as u32) << 16;
                    t /= 10;
                }
                fixed = (fixed & 0xffff_0000) | (t & 0xffff);
            }
            if c == NONE {
                break 'scan false;
            }
        }
        if flags(ctx, s) & SHORT != 0 {
            break 'scan true;
        }
        if c != b'e' as u32 && c != b'E' as u32 {
            break 'scan true;
        }
        n = n.wrapping_add(1);
        take!();
        if c == b'+' as u32 || c == b'-' as u32 {
            n = n.wrapping_add(1);
            take!();
        }
        if !is_digit(ctx, c) {
            n = 0;
            break 'scan true;
        }
        loop {
            n = n.wrapping_add(1);
            take!();
            if !is_digit(ctx, c) {
                break 'scan true;
            }
        }
    };
    if give_back {
        ungetc(ctx, c, s);
    }
    if (n as i32) <= 0 {
        return n;
    }
    n = n.wrapping_add(skipped);
    if flags(ctx, s) & ASSIGN == 0 {
        return n;
    }
    ctx.wr8(p, 0);
    let dbl = buf + 0x50;
    if flags(ctx, s) & SHORT != 0 {
        if ctx.rd8(buf) == b'-' {
            fixed = fixed.wrapping_neg();
        }
    } else {
        let f = ctx.rd32(STRTOD);
        ctx.call(f, Regs { eax: buf, edx: dbl, ..Regs::default() }, &[]);
    }
    let dst = next_arg(ctx, s, ap);
    let f = flags(ctx, s);
    if f & SHORT != 0 {
        ctx.wr32(dst, fixed);
    } else if f & (LONG | LONG_DOUBLE) != 0 {
        let (lo, hi) = (ctx.rd32(dbl), ctx.rd32(dbl + 4));
        ctx.wr32(dst, lo);
        ctx.wr32(dst.wrapping_add(4), hi);
    } else {
        let (lo, hi) = (ctx.rd32(dbl), ctx.rd32(dbl + 4));
        let r = ctx.call(DOUBLE_TO_FLOAT, Regs { eax: lo, edx: hi, ..Regs::default() }, &[]);
        ctx.wr32(dst, r.eax);
    }
    n
}

/// Guest `0x48e517`: the value of a digit in bases up to 16 (`0-9`, `a-f`, `A-F`), 16 for any
/// other code.
#[port(0x48e517, abi = "eax=c:u32 -> eax", check = 0x027d_a6e9, clobbers = "eflags")]
pub fn digit_value(ctx: &mut Ctx, c: u32) -> u32 {
    if (0x30..=0x39).contains(&(c as i32)) {
        return c - 0x30;
    }
    let l = tolower(ctx, c);
    if (0x61..=0x66).contains(&(l as i32)) { l - 0x57 } else { 0x10 }
}

/// Guest `0x48e327`: the integer conversions. `base` 0 takes `0x`/`0` prefixes for 16 and 8,
/// base 16 accepts a `0x`; `signed` allows a sign. Stores a dword (a word with `h`); returns
/// the characters taken (white space included), 0 when no digit was read.
#[port(
    0x48e327,
    frame = 0x20,
    abi = "eax=s:u32, edx=ap:u32, ebx=base:u32, ecx=signed:u32 -> eax",
    check = 0xf3c2_241f,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn conv_int(ctx: &mut Ctx, s: u32, ap: u32, base: u32, signed: u32) -> u32 {
    let mut base = base;
    let mut value: u32 = 0;
    let mut digits: u32 = 0;
    let mut skipped: u32 = 0;
    let mut sign = b'+' as u32;
    let mut c;
    loop {
        c = getc(ctx, s);
        if !is_space(ctx, c) {
            break;
        }
        skipped = skipped.wrapping_add(1);
    }
    let give_back = 'scan: {
        if flags(ctx, s) & EOF != 0 {
            break 'scan false;
        }
        let w = ctx.rd32(s + WIDTH);
        ctx.wr32(s + WIDTH, w.wrapping_sub(1));
        if w == 0 {
            break 'scan true;
        }
        if signed != 0 && (c == b'+' as u32 || c == b'-' as u32) {
            skipped = skipped.wrapping_add(1);
            sign = c;
            c = getc_counted(ctx, s);
            if c == NONE {
                break 'scan false;
            }
        }
        if base == 0 || base == 16 {
            if c == b'0' as u32 {
                digits = 1;
                c = getc_counted(ctx, s);
                if c == NONE {
                    break 'scan false;
                }
                if c == b'x' as u32 || c == b'X' as u32 {
                    c = getc_counted(ctx, s);
                    digits = 0;
                    skipped = skipped.wrapping_add(2);
                    if c == NONE {
                        break 'scan false;
                    }
                    base = 16;
                } else if base == 0 {
                    base = 8;
                }
            } else if base == 0 {
                base = 10;
            }
        }
        loop {
            let d = digit_value(ctx, c);
            if (d as i32) >= (base as i32) {
                break;
            }
            value = value.wrapping_mul(base).wrapping_add(d);
            digits = digits.wrapping_add(1);
            c = getc_counted(ctx, s);
            if c == NONE {
                break 'scan false;
            }
        }
        if c == b':' as u32 && flags(ctx, s) & COLON != 0 {
            loop {
                digits = digits.wrapping_add(1);
                c = getc_counted(ctx, s);
                if c == NONE {
                    break 'scan false;
                }
                let d = digit_value(ctx, c);
                if (d as i32) >= (base as i32) {
                    break;
                }
                value = value.wrapping_mul(base).wrapping_add(d);
            }
        }
        true
    };
    if give_back {
        ungetc(ctx, c, s);
    }
    if sign == b'-' as u32 {
        value = value.wrapping_neg();
    }
    if (digits as i32) <= 0 {
        return digits;
    }
    let n = digits.wrapping_add(skipped);
    if flags(ctx, s) & ASSIGN != 0 {
        let dst = next_arg(ctx, s, ap);
        if flags(ctx, s) & SHORT != 0 {
            ctx.wr16(dst, value as u16);
        } else {
            ctx.wr32(dst, value);
        }
    }
    n
}

/// Guest `0x48d942`: the scanf engine. Reads stream `s` by format `fmt`, storing through the
/// argument list at `ap`. Returns the number of assignments, or -1 when the input ended before
/// the first one.
#[port(
    0x48d942,
    frame = 0x18,
    abi = "eax=s:u32, edx=fmt:u32, ebx=ap:u32 -> eax",
    check = 0xdb9f_396a,
    clobbers = "edx, ebx, eflags"
)]
pub fn engine(ctx: &mut Ctx, s: u32, fmt: u32, ap: u32) -> u32 {
    let f = flags(ctx, s) & !EOF;
    set_flags(ctx, s, f);
    let mut assigned: u32 = 0;
    let mut chars: u32 = 0;
    let mut fmt = fmt;
    'run: loop {
        let c = ctx.rd8(fmt) as u32;
        fmt = fmt.wrapping_add(1);
        if c == 0 {
            break 'run;
        }
        // `Some(c)`: match the literal `c` in the input.
        let literal = if is_space(ctx, c) {
            chars = chars.wrapping_add(skip_space(ctx, s));
            None
        } else if c != b'%' as u32 {
            Some(c)
        } else {
            fmt = parse_spec(ctx, fmt, s);
            let conv = ctx.rd8(fmt) as u32;
            if conv != 0 {
                fmt = fmt.wrapping_add(1);
            }
            let r = match conv as u8 {
                b'e' | b'f' | b'g' | b'E' | b'G' => Some(conv_float(ctx, s, ap)),
                b'd' => Some(conv_int(ctx, s, ap, 10, 1)),
                b'i' => Some(conv_int(ctx, s, ap, 0, 1)),
                b'o' => Some(conv_int(ctx, s, ap, 8, 1)),
                b'u' => Some(conv_int(ctx, s, ap, 10, 0)),
                b'p' | b'x' | b'X' => Some(conv_int(ctx, s, ap, 16, 1)),
                b's' => Some(conv_string(ctx, s, ap)),
                b'c' => Some(conv_chars(ctx, s, ap)),
                b'[' => {
                    // The original passes the address of its format pointer (its frame's
                    // lowest dword); keep it in guest memory the same way.
                    let r = ctx.with_stack(0x18, |ctx, at| {
                        ctx.wr32(at, fmt);
                        let r = conv_set(ctx, s, ap, at);
                        fmt = ctx.rd32(at);
                        r
                    });
                    Some(r)
                }
                b'n' => {
                    conv_count(ctx, s, ap, chars);
                    None
                }
                _ => None,
            };
            if let Some(r) = r {
                if (r as i32) <= 0 {
                    break 'run;
                }
                chars = chars.wrapping_add(r);
                if flags(ctx, s) & ASSIGN != 0 {
                    assigned = assigned.wrapping_add(1);
                }
            }
            // `%%` matches a literal `%`.
            (conv == b'%' as u32).then_some(conv)
        };
        if let Some(c) = literal {
            let g = getc(ctx, s);
            if g != c {
                if flags(ctx, s) & EOF == 0 {
                    ungetc(ctx, g, s);
                }
                break 'run;
            }
            chars = chars.wrapping_add(1);
        }
        if flags(ctx, s) & EOF != 0 {
            // At the end of the input a pending `%n` still stores the count.
            if ctx.rd8(fmt) == b'%' {
                let p = parse_spec(ctx, fmt.wrapping_add(1), s);
                if ctx.rd8(p) == b'n' {
                    conv_count(ctx, s, ap, chars);
                }
            }
            break 'run;
        }
    }
    if assigned == 0 && flags(ctx, s) & EOF != 0 { NONE } else { assigned }
}

/// Guest `0x48c3f5`: `vsscanf(s, fmt, ap)`: runs the scanf engine over a string stream (its get
/// and unget callbacks, the string pointer at +8) built on the stack.
#[port(0x48c3f5, abi = "eax=s:u32, edx=fmt:u32, ebx=ap:u32 -> eax", check = 0x5ecd_d497, clobbers = "edx, ebx, eflags")]
pub fn vsscanf(ctx: &mut Ctx, s: u32, fmt: u32, ap: u32) -> u32 {
    // Two saved registers above the stream.
    ctx.with_stack(0x1c, |ctx, stream| {
        ctx.wr32(stream + GET, 0x0048_c3c8);
        ctx.wr32(stream + UNGET, 0x0048_c3f1);
        ctx.wr32(stream + STRING_POS, s);
        // The width and flag fields are left unset by the original; the engine sets them up.
        ctx.wr32(stream + WIDTH, 0);
        ctx.wr8(stream + FLAGS, 0);
        engine(ctx, stream, fmt, ap)
    })
}

/// Guest `0x48c41c`: `sscanf(s, fmt, ...)`; the variable arguments start after `fmt` on the
/// caller's stack and the caller pops them.
#[port(0x48c41c, abi = "stack0=s:u32, stack1=fmt:u32 -> eax", pop = 0, check = 0x6227_508c, clobbers = "eflags")]
pub fn sscanf(ctx: &mut Ctx, s: u32, fmt: u32) -> u32 {
    let args = ctx.sp().wrapping_add(0xc);
    // Two saved registers above the argument pointer.
    ctx.with_stack(0xc, |ctx, ap| {
        ctx.wr32(ap, args);
        vsscanf(ctx, s, fmt, ap)
    })
}

#[cfg(test)]
#[path = "scanf_tests.rs"]
mod more_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use rl_mem::Flat;

    pub(super) const STREAM: u32 = 0x53_0000;
    const FMT: u32 = 0x53_0100;
    pub(super) const INPUT: u32 = 0x53_0200;
    pub(super) const AP: u32 = 0x53_0300; // the va_list variable
    pub(super) const ARGS: u32 = 0x53_0310; // the pointers it walks
    pub(super) const OUT: u32 = 0x53_0400; // where they point, 0x40 bytes apart

    pub(super) fn backend() -> FlatBackend {
        let mut m = Flat::new();
        for c in 0..256u32 {
            let mut f = 0u8;
            if c == 32 || (9..=13).contains(&c) {
                f |= SPACE;
            }
            if (0x30..=0x39).contains(&c) {
                f |= DIGIT;
            }
            m.wr8(crate::crt::string::CTYPE + c + 1, f);
        }
        for i in 0..8 {
            m.wr8(BITS + i, 1 << i);
        }
        FlatBackend::new(m)
    }

    pub(super) fn put(ctx: &mut Ctx, at: u32, s: &[u8]) {
        for (i, b) in s.iter().chain(&[0]).enumerate() {
            ctx.wr8(at + i as u32, *b);
        }
    }

    /// Runs the engine as `sscanf(input, fmt, OUT, OUT+0x40, ...)`; returns its result.
    pub(super) fn scan(ctx: &mut Ctx, input: &[u8], fmt: &[u8]) -> u32 {
        put(ctx, INPUT, input);
        put(ctx, FMT, fmt);
        for i in 0..4 {
            ctx.wr32(ARGS + 4 * i, OUT + 0x40 * i);
        }
        ctx.wr32(AP, ARGS);
        ctx.wr32(STREAM + GET, 0x48c3c8);
        ctx.wr32(STREAM + UNGET, 0x48c3f1);
        ctx.wr32(STREAM + STRING_POS, INPUT);
        ctx.wr8(STREAM + FLAGS, 0);
        engine(ctx, STREAM, FMT, AP)
    }

    pub(super) fn text(ctx: &Ctx, at: u32) -> Vec<u8> {
        (0..).map(|i| ctx.rd8(at + i)).take_while(|b| *b != 0).collect()
    }

    #[test]
    fn integers() {
        let mut b = backend();
        let mut ctx = b.ctx();
        assert_eq!(scan(&mut ctx, b" -12 0x1f 017", b"%d %i %i"), 3);
        assert_eq!(ctx.rd32(OUT) as i32, -12);
        assert_eq!(ctx.rd32(OUT + 0x40), 0x1f);
        assert_eq!(ctx.rd32(OUT + 0x80), 0o17);
        assert_eq!(scan(&mut ctx, b"7,ff", b"%hd,%x"), 2);
        assert_eq!(ctx.rd16(OUT), 7);
        assert_eq!(ctx.rd32(OUT + 0x40), 0xff);
        assert_eq!(scan(&mut ctx, b"", b"%d"), NONE);
        assert_eq!(scan(&mut ctx, b"x", b"%d"), 0);
    }

    #[test]
    fn strings_sets_and_counts() {
        let mut b = backend();
        let mut ctx = b.ctx();
        assert_eq!(scan(&mut ctx, b"  ab cd", b"%s%n %1c"), 2);
        assert_eq!(text(&ctx, OUT), b"ab");
        assert_eq!(ctx.rd32(OUT + 0x40), 4);
        assert_eq!(ctx.rd8(OUT + 0x80), b'c');
        assert_eq!(scan(&mut ctx, b"a%b", b"a%%%c"), 1);
        assert_eq!(ctx.rd8(OUT), b'b');
    }

    /// One `%[` per backend: the set is cleared by the game's memset (`0x48c3b0`), which is guest
    /// code here, so the set must start out zero.
    #[test]
    fn sets() {
        let mut b = backend();
        let mut ctx = b.ctx();
        // No ranges: the set is `]`, `a`, `-`, `c`.
        assert_eq!(scan(&mut ctx, b"abc]x-y", b"%[]a-c]%*c%2s"), 2);
        assert_eq!(text(&ctx, OUT), b"a");
        assert_eq!(text(&ctx, OUT + 0x40), b"c]");
        let mut b = backend();
        let mut ctx = b.ctx();
        assert_eq!(scan(&mut ctx, b"bc]x-y", b"%[^-]-%s"), 2);
        assert_eq!(text(&ctx, OUT), b"bc]x");
        assert_eq!(text(&ctx, OUT + 0x40), b"y");
    }

    #[test]
    fn literal_percent() {
        let mut b = backend();
        let mut ctx = b.ctx();
        assert_eq!(scan(&mut ctx, b"a%b", b"a%%%c"), 1);
        assert_eq!(ctx.rd8(OUT), b'b');
    }

    #[test]
    fn fixed_point() {
        let mut b = backend();
        let mut ctx = b.ctx();
        assert_eq!(scan(&mut ctx, b"-2.5", b"%hf"), 1);
        assert_eq!(ctx.rd32(OUT), (-(0x2_8000i32)) as u32);
    }

    #[test]
    fn vsscanf_reads_through_the_string_stream() {
        let mut b = backend();
        let mut ctx = b.ctx();
        put(&mut ctx, INPUT, b"42 x\0");
        put(&mut ctx, FMT, b"%d\0");
        ctx.wr32(AP, ARGS);
        ctx.wr32(ARGS, OUT);
        assert_eq!(vsscanf(&mut ctx, INPUT, FMT, AP), 1);
        assert_eq!(ctx.rd32(OUT), 42);
    }

    #[test]
    fn spec_modifiers_and_widths() {
        let mut b = backend();
        let mut ctx = b.ctx();
        // `*` suppresses the assignment, a width limits the digits, `l`/`N`/`F`/`L`/`w` are accepted.
        assert_eq!(scan(&mut ctx, b"11 2233 5", b"%*d %2d%ld"), 2);
        assert_eq!(ctx.rd32(OUT), 22);
        assert_eq!(ctx.rd32(OUT + 0x40), 33);
        for spec in [&b"%Nd"[..], b"%Fd", b"%ld", b"%wd", b"%Ld", b"%hd"] {
            assert_eq!(scan(&mut ctx, b"9", spec), 1, "{}", String::from_utf8_lossy(spec));
            assert_eq!(ctx.rd8(OUT), 9);
        }
        assert_eq!(scan(&mut ctx, b"  7 12", b"%u %o"), 2);
        assert_eq!(ctx.rd32(OUT), 7);
        assert_eq!(ctx.rd32(OUT + 0x40), 0o12);
        // Sign and zero forms: only run for the paths they take.
        let _ = scan(&mut ctx, b"  +7 -0 12", b"%u %d %o");
        assert_eq!(scan(&mut ctx, b"1f 0X2A", b"%X %x"), 2);
        assert_eq!(ctx.rd32(OUT), 0x1f);
        assert_eq!(ctx.rd32(OUT + 0x40), 0x2a);
        assert_eq!(scan(&mut ctx, b"7", b"%2147483647d"), 1);
    }

    #[test]
    fn fixed_point_forms() {
        let mut b = backend();
        let mut ctx = b.ctx();
        assert_eq!(scan(&mut ctx, b"3", b"%hf"), 1);
        assert_eq!(ctx.rd32(OUT), 0x3_0000);
        assert_eq!(scan(&mut ctx, b"0.5 +1.25", b"%hf %hf"), 2);
        assert_eq!(ctx.rd32(OUT), 0x8000);
        assert_eq!(ctx.rd32(OUT + 0x40), 0x1_4000);
        // Paths only: suppression, a width cutting the number, exponents, and no number at all.
        for (input, fmt) in [(&b"1.5e3"[..], &b"%hf"[..]), (b"1.5", b"%*hf"), (b"1.5", b"%2hf"), (b"x", b"%hf")] {
            let _ = scan(&mut ctx, input, fmt);
        }
        assert_eq!(scan(&mut ctx, b"", b"%hf"), NONE);
    }

    #[test]
    fn strings_chars_and_literals() {
        let mut b = backend();
        let mut ctx = b.ctx();
        assert_eq!(scan(&mut ctx, b"abcdef", b"%3c%2s"), 2);
        assert_eq!(&text(&ctx, OUT)[..3], b"abc");
        assert_eq!(text(&ctx, OUT + 0x40), b"de");
        assert_eq!(scan(&mut ctx, b"", b"%s"), NONE);
        assert_eq!(scan(&mut ctx, b"   ", b"%s"), NONE);
        assert_eq!(scan(&mut ctx, b"", b"%[a]"), NONE);
        for (input, fmt) in
            [(&b"abc"[..], &b"%*3c%c"[..]), (b"x y", b"x y"), (b"xz", b"xy"), (b"12", b"%d%n"), (b"ab", b"%[a-b]%n")]
        {
            let _ = scan(&mut ctx, input, fmt);
        }
    }
}
