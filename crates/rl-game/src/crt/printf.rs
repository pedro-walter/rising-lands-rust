//! The C runtime's printf engine (`sprintf` in [`super::stdio`] is its only user).
//!
//! The engine keeps a conversion record on its stack (`s` below) that the put callback also
//! sees: +0 output pointer, +4 field width, +8 precision (then the number of characters of the
//! converted text to emit), +0xc leading zeros, +0x10 output count, +0x14 flags, +0x15 the
//! conversion character, +0x16 the pad character, +0x17 the prefix (sign or `0x`, NUL-terminated).
//! Flags: 1 `#`, 2 space, 4 `+`, 8 `-`, 0x10 `h`, 0x20 `l`/`w`, 0x40 `N`/`L`, 0x80 `F` (far).
//!
//! Floating-point conversions (`e`, `f`, `g` without `h`) go through the formatter hook at
//! `0x4993cc` (guest code, not ported: no format string in the game uses them). `%hf` is the
//! runtime's 16.16 fixed-point conversion.

use crate::port::{Ctx, Mem, Regs, port};

use super::string::{itoa, utoa_with};

/// Record fields.
const WIDTH: u32 = 0x4;
const PREC: u32 = 0x8;
const ZEROS: u32 = 0xc;
const COUNT: u32 = 0x10;
const FLAGS: u32 = 0x14;
const CHAR: u32 = 0x15;
const PAD: u32 = 0x16;
const PREFIX: u32 = 0x17;

/// The floating-point formatter hook (set at start-up to `0x490254`).
const FLOAT_HOOK: u32 = 0x0049_93cc;
/// The digit table of [`utoa2`].
const DIGITS: u32 = 0x0049_12f5;

const NONE: u32 = 0xffff_ffff;

fn or8(ctx: &mut Ctx, addr: u32, bits: u8) {
    let v = ctx.rd8(addr) | bits;
    ctx.wr8(addr, v);
}

fn and8(ctx: &mut Ctx, addr: u32, bits: u8) {
    let v = ctx.rd8(addr) & bits;
    ctx.wr8(addr, v);
}

/// Takes the next dword of the variable arguments (`*ap` is advanced by `size` first).
fn next_arg(ctx: &mut Ctx, ap: u32, size: u32) -> u32 {
    let a = ctx.rd32(ap).wrapping_add(size);
    ctx.wr32(ap, a);
    a.wrapping_sub(size)
}

/// Calls the put callback with character `c` for record `s`.
fn put(ctx: &mut Ctx, putc: u32, s: u32, c: u8, ap: u32, p: u32) {
    ctx.call(putc, Regs { eax: s, edx: u32::from(c), esi: ap, edi: p, ebp: 4, ..Regs::default() }, &[]);
}

/// Pads the field with the record's pad character while the width, counted down, stays >= 0.
fn pad_field(ctx: &mut Ctx, putc: u32, s: u32, ap: u32, p: u32) {
    loop {
        let w = ctx.rd32(s + WIDTH).wrapping_sub(1);
        ctx.wr32(s + WIDTH, w);
        if (w as i32) < 0 {
            break;
        }
        let pad = ctx.rd8(s + PAD);
        put(ctx, putc, s, pad, ap, p);
    }
}

/// Guest `0x48efe8`: the printf engine: formats `fmt` with the arguments at `*ap` (a pointer to
/// the argument pointer, advanced as they are taken), handing each character to `putc` with
/// the conversion record (its +0 is `dest`). Returns the number of characters put.
#[port(
    0x48efe8,
    abi = "eax=dest:u32, edx=fmt:u32, ebx=ap:u32, ecx=putc:u32 -> eax",
    check = 0x6c90_bb93,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn format(ctx: &mut Ctx, dest: u32, fmt: u32, ap: u32, putc: u32) -> u32 {
    // Four saved registers, then: the conversion buffer (+0), the record (+0x28), the callback
    // (+0x44) and an empty string (+0x48).
    ctx.with_stack(0x5c, |ctx, local| {
        let (buf, s, empty) = (local, local + 0x28, local + 0x48);
        ctx.wr32(local + 0x44, putc);
        ctx.wr32(s, dest);
        ctx.wr8(empty, 0);
        ctx.wr8(s + FLAGS, 0);
        ctx.wr32(s + COUNT, 0);
        let mut p = fmt;
        loop {
            let c = ctx.rd8(p);
            if c == 0 {
                break;
            }
            if c != b'%' {
                p = p.wrapping_add(1);
                put(ctx, putc, s, c, ap, p);
                continue;
            }
            let q = parse_spec(ctx, p.wrapping_add(1), ap, s);
            let conv = ctx.rd8(q);
            p = q.wrapping_add(1);
            ctx.wr8(s + CHAR, conv);
            if conv == 0 {
                break;
            }
            if conv == b'n' {
                let fl = ctx.rd8(s + FLAGS);
                let size = if fl & 0x80 != 0 { 8 } else { 4 };
                let at = next_arg(ctx, ap, size);
                let target = ctx.rd32(at);
                let n = ctx.rd32(s + COUNT);
                if fl & 0x20 == 0 && fl & 0x10 != 0 {
                    ctx.wr16(target, n as u16);
                } else {
                    ctx.wr32(target, n);
                }
                continue;
            }
            let mut text = convert(ctx, buf, ap, s, empty);
            if ctx.rd8(s + FLAGS) & 8 == 0 && ctx.rd8(s + PAD) == b' ' {
                pad_field(ctx, putc, s, ap, p);
            }
            let mut q = s + PREFIX;
            loop {
                let b = ctx.rd8(q);
                if b == 0 {
                    break;
                }
                q = q.wrapping_add(1);
                put(ctx, putc, s, b, ap, p);
            }
            loop {
                let z = ctx.rd32(s + ZEROS);
                ctx.wr32(s + ZEROS, z.wrapping_sub(1));
                if z == 0 {
                    break;
                }
                put(ctx, putc, s, b'0', ap, p);
            }
            if ctx.rd8(s + FLAGS) & 8 == 0 && ctx.rd8(s + PAD) != b' ' {
                pad_field(ctx, putc, s, ap, p);
            }
            let conv = ctx.rd8(s + CHAR);
            let step = if matches!(conv, b's' | b'S') && ctx.rd8(s + FLAGS) & 0x20 != 0 { 2 } else { 1 };
            loop {
                let n = ctx.rd32(s + PREC);
                ctx.wr32(s + PREC, n.wrapping_sub(1));
                if n == 0 {
                    break;
                }
                let b = ctx.rd8(text);
                put(ctx, putc, s, b, ap, p);
                text = text.wrapping_add(step);
            }
            if ctx.rd8(s + FLAGS) & 8 != 0 && (ctx.rd32(s + WIDTH) as i32) > 0 {
                loop {
                    let w = ctx.rd32(s + WIDTH);
                    ctx.wr32(s + WIDTH, w.wrapping_sub(1));
                    if w == 0 {
                        break;
                    }
                    put(ctx, putc, s, b' ', ap, p);
                }
            }
        }
        ctx.rd32(s + COUNT)
    })
}

/// Guest `0x48f2c2`: parses the flags, width (digits or `*`), precision (`.` digits or `.*`;
/// a negative `*` gives -1) and size letter of a conversion at `p` into record `s`. Returns the
/// address of the conversion character. A negative `*` width means `-` and its magnitude.
#[port(
    0x48f2c2,
    frame = 0xc,
    abi = "eax=p:u32, edx=ap:u32, ebx=s:u32 -> eax",
    check = 0x2472_1fcc,
    clobbers = "edx, eflags"
)]
pub fn parse_spec(ctx: &mut Ctx, p: u32, ap: u32, s: u32) -> u32 {
    let digit = |c: u8| c.is_ascii_digit();
    ctx.wr8(s + PREFIX, 0);
    ctx.wr8(s + PAD, b' ');
    let mut p = parse_flags(ctx, p, s);
    ctx.wr32(s + WIDTH, 0);
    let c = ctx.rd8(p);
    if digit(c) {
        loop {
            let w = ctx.rd32(s + WIDTH).wrapping_mul(10).wrapping_add(u32::from(ctx.rd8(p) - b'0'));
            p = p.wrapping_add(1);
            ctx.wr32(s + WIDTH, w);
            if !digit(ctx.rd8(p)) {
                break;
            }
        }
    } else if c == b'*' {
        let at = next_arg(ctx, ap, 4);
        let w = ctx.rd32(at);
        ctx.wr32(s + WIDTH, w);
        if (w as i32) < 0 {
            ctx.wr32(s + WIDTH, w.wrapping_neg());
            or8(ctx, s + FLAGS, 8);
        }
        p = p.wrapping_add(1);
    }
    ctx.wr32(s + PREC, NONE);
    if ctx.rd8(p) == b'.' {
        p = p.wrapping_add(1);
        ctx.wr32(s + PREC, 0);
        if ctx.rd8(p) == b'*' {
            let at = next_arg(ctx, ap, 4);
            let v = ctx.rd32(at);
            ctx.wr32(s + PREC, v);
            if (v as i32) < 0 {
                ctx.wr32(s + PREC, NONE);
            }
            p = p.wrapping_add(1);
        } else {
            while digit(ctx.rd8(p)) {
                let v = ctx.rd32(s + PREC).wrapping_mul(10).wrapping_add(u32::from(ctx.rd8(p) - b'0'));
                p = p.wrapping_add(1);
                ctx.wr32(s + PREC, v);
            }
        }
    }
    let bits = match ctx.rd8(p) {
        b'N' | b'L' => 0x40,
        b'F' => 0x80,
        b'h' => 0x10,
        b'l' | b'w' => 0x20,
        _ => return p,
    };
    or8(ctx, s + FLAGS, bits);
    p.wrapping_add(1)
}

/// Guest `0x48f400`: clears the flags of record `s` and reads the flag characters at `p`
/// (`-` 8, `#` 1, `+` 4 clearing space, space 2 unless `+`, `0` makes the pad character `0`).
/// Returns the address after them.
#[port(0x48f400, abi = "eax=p:u32, edx=s:u32 -> eax", check = 0xa77f_78d1, clobbers = "eflags")]
pub fn parse_flags(ctx: &mut Ctx, p: u32, s: u32) -> u32 {
    ctx.wr8(s + FLAGS, 0);
    let mut p = p;
    loop {
        match ctx.rd8(p) {
            b'-' => or8(ctx, s + FLAGS, 8),
            b'#' => or8(ctx, s + FLAGS, 1),
            b'+' => {
                let v = (ctx.rd8(s + FLAGS) | 4) & 0xfd;
                ctx.wr8(s + FLAGS, v);
            }
            b' ' => {
                if ctx.rd8(s + FLAGS) & 4 == 0 {
                    or8(ctx, s + FLAGS, 2);
                }
            }
            b'0' => ctx.wr8(s + PAD, b'0'),
            _ => return p,
        }
        p = p.wrapping_add(1);
    }
}

/// An integer argument for `o`, `u`, `x`, `X`: a zero-extended word with `h`, else a dword.
fn unsigned_arg(ctx: &mut Ctx, ap: u32, s: u32) -> u32 {
    let fl = ctx.rd8(s + FLAGS);
    let at = next_arg(ctx, ap, 4);
    if fl & 0x20 == 0 && fl & 0x10 != 0 { u32::from(ctx.rd16(at)) } else { ctx.rd32(at) }
}

/// Guest `0x48f600`: converts the argument of the conversion in record `s` to text, in `buf`
/// for numbers and characters (`empty` stands for a null string). Sets the record's prefix,
/// leading zeros, the count of characters to emit and the width left for padding; returns the
/// text's address. (The original also returns the text's segment in EDX; its only caller reads
/// the segment register instead.)
#[port(
    0x48f600,
    frame = 0x1c,
    abi = "eax=buf:u32, edx=ap:u32, ebx=s:u32, ecx=empty:u32 -> eax",
    check = 0xebf2_2153,
    clobbers = "ebx, ecx, edx, eflags"
)]
pub fn convert(ctx: &mut Ctx, buf: u32, ap: u32, s: u32, empty: u32) -> u32 {
    let conv = ctx.rd8(s + CHAR);
    ctx.wr32(s + ZEROS, 0);
    let mut value = 0;
    match conv {
        b'o' | b'u' | b'x' | b'X' => {
            value = unsigned_arg(ctx, ap, s);
            and8(ctx, s + FLAGS, 0xf9);
            if ctx.rd32(s + PREC) != NONE {
                ctx.wr8(s + PAD, b' ');
            }
        }
        b'd' | b'i' if ctx.rd32(s + PREC) != NONE => ctx.wr8(s + PAD, b' '),
        _ => {}
    }
    let mut sign = true;
    let mut text = buf;
    let mut len: u32;
    // Integer conversions end here: an explicit zero precision prints nothing for 0.
    let integer_end = |ctx: &mut Ctx, digits: u32| {
        if ctx.rd32(s + PREC) == 0 && ctx.rd8(digits) == b'0' {
            ctx.wr8(buf, 0);
        }
        strnlen(ctx, buf, NONE)
    };
    match conv {
        b'e' | b'E' | b'g' | b'G' => {
            text = float_hook(ctx, buf, ap, s).0;
            len = strnlen(ctx, text, NONE);
        }
        b'f' | b'F' => {
            if ctx.rd8(s + FLAGS) & 0x10 != 0 {
                let at = next_arg(ctx, ap, 4);
                let v = ctx.rd32(at);
                fixed(ctx, buf, v, s);
            } else {
                text = float_hook(ctx, buf, ap, s).0;
            }
            len = strnlen(ctx, text, NONE);
        }
        b'o' => {
            let mut digits = buf;
            if ctx.rd8(s + FLAGS) & 1 != 0 {
                ctx.wr8(buf, b'0');
                digits = buf.wrapping_add(1);
            }
            itoa2(ctx, value, digits, 8);
            len = integer_end(ctx, digits);
        }
        b'd' | b'i' => {
            let fl = ctx.rd8(s + FLAGS);
            let at = next_arg(ctx, ap, 4);
            if fl & 0x20 != 0 {
                let v = ctx.rd32(at);
                itoa2(ctx, v, buf, 10);
            } else if fl & 0x10 != 0 {
                let v = ctx.rd16(at) as i16 as i32 as u32;
                itoa2(ctx, v, buf, 10);
            } else {
                let v = ctx.rd32(at);
                itoa(ctx, v, buf, 10);
            }
            len = integer_end(ctx, buf);
        }
        b'u' | b'x' | b'X' => {
            let mut radix = 10;
            if conv != b'u' {
                if ctx.rd8(s + FLAGS) & 1 != 0 && value != 0 {
                    ctx.wr8(s + PREFIX, b'0');
                    ctx.wr8(s + PREFIX + 2, 0);
                    ctx.wr8(s + PREFIX + 1, conv);
                }
                radix = 16;
            }
            utoa2(ctx, value, buf, radix);
            if conv == b'X' {
                strupr(ctx, buf);
            }
            len = integer_end(ctx, buf);
        }
        b'p' | b'P' => {
            if ctx.rd32(s + WIDTH) == 0 {
                let w = if ctx.rd8(s + FLAGS) & 0x80 != 0 { 0xd } else { 8 };
                ctx.wr32(s + WIDTH, w);
            }
            and8(ctx, s + FLAGS, 0xf9);
            let at = next_arg(ctx, ap, 4);
            let far = ctx.rd8(s + FLAGS) & 0x80 != 0;
            let offset = ctx.rd32(at);
            if far {
                let at = next_arg(ctx, ap, 4);
                let seg = ctx.rd32(at) & 0xffff;
                hex_pad(ctx, seg, buf, 4);
                ctx.wr8(buf + 4, b':');
                hex_pad(ctx, offset, buf + 5, 8);
            } else {
                hex_pad(ctx, offset, buf, 8);
            }
            if conv == b'P' {
                strupr(ctx, buf);
            }
            len = strnlen(ctx, buf, NONE);
        }
        b's' | b'S' => {
            let far = ctx.rd8(s + FLAGS) & 0x80 != 0;
            text = if far {
                let at = next_arg(ctx, ap, 8);
                let offset = ctx.rd32(at);
                let seg = ctx.rd16(at + 4);
                if offset != 0 || seg != 0 { offset } else { empty }
            } else {
                let at = next_arg(ctx, ap, 4);
                let offset = ctx.rd32(at);
                if offset != 0 { offset } else { empty }
            };
            let fl = ctx.rd8(s + FLAGS) & 0xf9;
            sign = false;
            ctx.wr8(s + FLAGS, fl);
            if conv == b'S' {
                // A counted string: a length word (`l`) or byte, then the characters.
                if fl & 0x20 != 0 {
                    len = u32::from(ctx.rd16(text));
                    text = text.wrapping_add(2);
                } else {
                    len = u32::from(ctx.rd8(text));
                    text = text.wrapping_add(1);
                }
            } else {
                let max = ctx.rd32(s + PREC);
                len = if fl & 0x20 != 0 { wcsnlen(ctx, text, max) } else { strnlen(ctx, text, max) };
            }
        }
        b'c' => {
            let at = next_arg(ctx, ap, 4);
            let c = ctx.rd8(at);
            ctx.wr8(buf + 1, 0);
            ctx.wr8(buf, c);
            ctx.wr32(s + PREC, 1);
            and8(ctx, s + FLAGS, 0xf9);
            sign = false;
            len = 1;
        }
        _ => {
            // Anything else (`%%` among them) prints the character itself, unpadded.
            ctx.wr32(s + WIDTH, 0);
            ctx.wr8(buf + 1, 0);
            ctx.wr8(buf, conv);
            ctx.wr32(s + PREC, 1);
            and8(ctx, s + FLAGS, 0xf9);
            sign = false;
            len = 1;
        }
    }
    if sign {
        if ctx.rd8(text) == b'-' {
            text = text.wrapping_add(1);
            ctx.wr8(s + PREFIX, b'-');
            len = len.wrapping_sub(1);
            ctx.wr8(s + PREFIX + 1, 0);
        } else if ctx.rd8(s + FLAGS) & 2 != 0 {
            ctx.wr8(s + PREFIX, b' ');
            ctx.wr8(s + PREFIX + 1, 0);
        } else if ctx.rd8(s + FLAGS) & 4 != 0 {
            ctx.wr8(s + PREFIX, b'+');
            ctx.wr8(s + PREFIX + 1, 0);
        }
        let prec = ctx.rd32(s + PREC);
        if (len as i32) > (prec as i32) {
            ctx.wr32(s + PREC, len);
        } else {
            ctx.wr32(s + ZEROS, prec.wrapping_sub(len));
        }
    }
    if ctx.rd8(s + PAD) == b'*' {
        ctx.wr8(s + PREFIX, 0);
        and8(ctx, s + FLAGS, 0xf9);
    }
    let prec = ctx.rd32(s + PREC);
    if (prec == NONE || (len as i32) < (prec as i32)) && ctx.rd8(s + CHAR) != b'c' {
        ctx.wr32(s + PREC, len);
    }
    let prefix = strnlen(ctx, s + PREFIX, NONE);
    let used = prefix.wrapping_add(ctx.rd32(s + PREC)).wrapping_add(ctx.rd32(s + ZEROS));
    let w = ctx.rd32(s + WIDTH).wrapping_sub(used);
    ctx.wr32(s + WIDTH, w);
    text
}

/// Guest `0x48f5f9`: the floating-point conversion, through the formatter hook at `0x4993cc`
/// (`0x490254`). Returns the text's address and its segment (which the original's caller loads).
#[port(0x48f5f9, abi = "eax=buf:u32, edx=ap:u32, ebx=s:u32 -> eax, edx", check = 0xa569_38b4, clobbers = "ebx, eflags")]
pub fn float_hook(ctx: &mut Ctx, buf: u32, ap: u32, s: u32) -> (u32, u32) {
    let f = ctx.rd32(FLOAT_HOOK);
    let r = ctx.call(f, Regs { eax: buf, edx: ap, ebx: s, ..Regs::default() }, &[]);
    (r.eax, r.edx)
}

/// Guest `0x48f45f`: the length of the string at `s`, at most `max` (compared for equality,
/// so -1 means no limit).
#[port(0x48f45f, abi = "eax=s:u32, ebx=max:u32 -> eax", check = 0xd910_df95, clobbers = "edx, ebx, eflags")]
pub fn strnlen(ctx: &mut Ctx, s: u32, max: u32) -> u32 {
    let mut n = 0u32;
    while ctx.rd8(s.wrapping_add(n)) != 0 && n != max {
        n = n.wrapping_add(1);
    }
    n
}

/// Guest `0x48f483`: [`strnlen`] for a string of 16-bit characters.
#[port(0x48f483, abi = "eax=s:u32, ebx=max:u32 -> eax", check = 0xa8f7_dc52, clobbers = "ebx, eflags")]
pub fn wcsnlen(ctx: &mut Ctx, s: u32, max: u32) -> u32 {
    let mut n = 0u32;
    while ctx.rd16(s.wrapping_add(n.wrapping_mul(2))) != 0 && n != max {
        n = n.wrapping_add(1);
    }
    n
}

/// Guest `0x48f4a6`: `v` in hex, right-aligned in `width` characters with leading zeros, at
/// `buf` (NUL-terminated after `width`).
#[port(
    0x48f4a6,
    abi = "eax=v:u32, edx=buf:u32, ebx=width:u32",
    check = 0x1381_7c7e,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn hex_pad(ctx: &mut Ctx, v: u32, buf: u32, width: u32) {
    itoa(ctx, v, buf, 16);
    let len = (0u32..).find(|&i| ctx.rd8(buf.wrapping_add(i)) == 0).unwrap_or(0);
    let mut left = width.wrapping_sub(1);
    let (mut src, mut dst) = (buf.wrapping_add(len), buf.wrapping_add(width).wrapping_sub(1));
    while src != buf {
        src = src.wrapping_sub(1);
        let c = ctx.rd8(src);
        left = left.wrapping_sub(1);
        ctx.wr8(dst, c);
        dst = dst.wrapping_sub(1);
    }
    let mut at = buf.wrapping_add(left);
    while (left as i32) >= 0 {
        left = left.wrapping_sub(1);
        ctx.wr8(at, b'0');
        at = at.wrapping_sub(1);
    }
    ctx.wr8(buf.wrapping_add(width), 0);
}

/// Guest `0x48f504`: the 16.16 fixed-point value `v` in decimal at `buf`, with the record's
/// precision as the number of decimals (4 when none was given), rounded half up.
#[port(0x48f504, abi = "eax=buf:u32, edx=v:u32, ebx=s:u32", check = 0xee11_08b6, clobbers = "eax, edx, ebx, eflags")]
pub fn fixed(ctx: &mut Ctx, buf: u32, v: u32, s: u32) {
    let (mut v, mut p) = (v, buf);
    if (v as i32) < 0 {
        v = v.wrapping_neg();
        ctx.wr8(buf, b'-');
        p = buf.wrapping_add(1);
    }
    if ctx.rd32(s + PREC) == NONE {
        ctx.wr32(s + PREC, 4);
    }
    itoa(ctx, v >> 16, p, 10);
    let start = p;
    let mut end = p;
    while ctx.rd8(end) != 0 {
        end = end.wrapping_add(1);
    }
    if ctx.rd32(s + PREC) != 0 {
        ctx.wr8(end, b'.');
        end = end.wrapping_add(1);
        let mut i = 0i32;
        while i < ctx.rd32(s + PREC) as i32 {
            v = (v & 0xffff).wrapping_mul(10);
            ctx.wr8(end, ((v >> 16) as u8).wrapping_add(b'0'));
            i += 1;
            end = end.wrapping_add(1);
        }
        ctx.wr8(end, 0);
    }
    if v & 0x8000 == 0 {
        return;
    }
    // Round up: carry through the nines; a carry out of the first digit shifts in a `1`.
    let mut c = end;
    loop {
        if c == start {
            ctx.wr8(start, b'1');
            let mut q = start.wrapping_add(1);
            while ctx.rd8(q) == b'0' {
                q = q.wrapping_add(1);
            }
            if ctx.rd8(q) == b'.' {
                ctx.wr8(q, b'0');
                ctx.wr8(q.wrapping_add(1), b'.');
                q = q.wrapping_add(2);
                while ctx.rd8(q) == b'0' {
                    q = q.wrapping_add(1);
                }
            }
            ctx.wr8(q, b'0');
            ctx.wr8(q.wrapping_add(1), 0);
            return;
        }
        c = c.wrapping_sub(1);
        if ctx.rd8(c) == b'.' {
            c = c.wrapping_sub(1);
        }
        let d = ctx.rd8(c);
        if d != b'9' {
            ctx.wr8(c, d.wrapping_add(1));
            return;
        }
        ctx.wr8(c, b'0');
    }
}

/// Guest `0x48fae9`: upper-cases the string at `s` in place ([`toupper`]).
#[port(0x48fae9, abi = "eax=s:u32", check = 0x75b5_8222, clobbers = "eax, eflags")]
pub fn strupr(ctx: &mut Ctx, s: u32) {
    let mut p = s;
    while ctx.rd8(p) != 0 {
        let c = toupper(ctx, u32::from(ctx.rd8(p)));
        ctx.wr8(p, c as u8);
        p = p.wrapping_add(1);
    }
}

/// Guest `0x49137f`: `toupper` for ASCII letters (signed compares).
#[port(0x49137f, abi = "eax=c:u32 -> eax", check = 0xbefc_b910, clobbers = "eflags")]
pub fn toupper(_ctx: &mut Ctx, c: u32) -> u32 {
    if (0x61..=0x7a).contains(&(c as i32)) { c - 0x20 } else { c }
}

/// Guest `0x49131a`: the printf engine's own copy of [`super::string::utoa`] (its digit table
/// is at `0x4912f5`). Returns `buf`.
#[port(
    0x49131a,
    abi = "eax=v:u32, edx=buf:u32, ebx=radix:u32 -> eax",
    check = 0x9bf0_198a,
    clobbers = "edx, ebx, eflags"
)]
pub fn utoa2(ctx: &mut Ctx, v: u32, buf: u32, radix: u32) -> u32 {
    utoa_with(ctx, DIGITS, v, buf, radix)
}

/// Guest `0x491364`: the printf engine's copy of [`itoa`] (over [`utoa2`]). Returns `buf`.
#[port(
    0x491364,
    abi = "eax=v:u32, edx=buf:u32, ebx=radix:u32 -> eax",
    check = 0x3240_f721,
    clobbers = "edx, ebx, eflags"
)]
pub fn itoa2(ctx: &mut Ctx, v: u32, buf: u32, radix: u32) -> u32 {
    let (mut v, mut p) = (v, buf);
    if radix == 10 && (v as i32) < 0 {
        v = v.wrapping_neg();
        ctx.wr8(buf, b'-');
        p = buf.wrapping_add(1);
    }
    utoa2(ctx, v, p, radix);
    buf
}

#[cfg(test)]
#[path = "printf_tests.rs"]
mod tests;
