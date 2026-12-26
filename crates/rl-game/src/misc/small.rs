//! Small flag, counter and table helpers (P3-005). Roles are inferred from the callers.

use crate::groups::List;
use crate::layout::misc::PALETTE_ARG;
use crate::layout::objectives::VICTORY_FLAG;
use crate::layout::sprites::*;
use crate::port::{Ctx, Mem, Regs, port};

/// The palette routine `0x43ee31` (not ported: it goes through DirectDraw COM calls).
const SET_PALETTE: u32 = 0x43ee31;

/// Guest `0x4581b6`: the byte at [`BYTE_4E1B0E`] in AL.
#[port(0x4581b6, abi = "-> al", check = 0xc341_359f)]
pub fn byte_4e1b0e(ctx: &mut Ctx) -> u8 {
    BYTE_4E1B0E.get(ctx)
}

/// Guest `0x4585e4`: the victory flag in AL.
#[port(0x4585e4, abi = "-> al", check = 0xbe0b_4e09)]
pub fn victory_flag(ctx: &mut Ctx) -> u8 {
    VICTORY_FLAG.get(ctx)
}

/// Guest `0x45d015`: raises [`COUNTER_496D40`] by one.
#[port(0x45d015, abi = "", check = 0x251a_9d41, clobbers = "eflags")]
pub fn bump_counter(ctx: &mut Ctx) {
    let v = COUNTER_496D40.get(ctx).wrapping_add(1);
    COUNTER_496D40.set(ctx, v);
}

/// Guest `0x45e88f`: sets each of the 10 entries of [`DEFAULT_TABLE`] to `(0x29b1, 1, 0)`, and
/// raises [`DEFAULT_TABLE_DIRTY`] if one was different.
#[port(0x45e88f, abi = "", check = 0x0c62_7af7, clobbers = "eax, eflags")]
pub fn reset_default_table(ctx: &mut Ctx) {
    for i in 0..10 {
        let e = DEFAULT_TABLE + i * 6;
        if ctx.rd16(e) != 0x29b1 || ctx.rd16(e + 2) != 1 || ctx.rd16(e + 4) != 0 {
            DEFAULT_TABLE_DIRTY.set(ctx, 1);
        }
        ctx.wr16(e, 0x29b1);
        ctx.wr16(e + 2, 1);
        ctx.wr16(e + 4, 0);
    }
}

/// Guest `0x45ecd4`: stores five words in the record `index` of [`RECORD_PTRS`].
#[port(
    0x45ecd4,
    abi = "eax=index:u8, edx=a:u16, ebx=b:u16, ecx=c:u16, stack0=d:u16, stack1=e:u16",
    check = 0x05a7_4bfa,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn set_record(ctx: &mut Ctx, index: u8, a: u16, b: u16, c: u16, d: u16, e: u16) {
    let p = ctx.rd32(RECORD_PTRS + index as u32 * 4);
    ctx.wr16(p, a);
    let p = ctx.rd32(RECORD_PTRS + index as u32 * 4);
    ctx.wr16(p + 2, b);
    let p = ctx.rd32(RECORD_PTRS + index as u32 * 4);
    ctx.wr16(p + 4, c);
    let p = ctx.rd32(RECORD_PTRS + index as u32 * 4);
    ctx.wr16(p + 6, d);
    let p = ctx.rd32(RECORD_PTRS + index as u32 * 4);
    ctx.wr16(p + 8, e);
}

/// Guest `0x45f5ac`: appends the three bytes to [`LOG_ENTRIES`] at the index [`LOG_COUNT`] (no
/// bound check; the count wraps at 256) and raises the count.
#[port(0x45f5ac, abi = "eax=a:u8, edx=b:u8, ebx=c:u8", check = 0x6bcb_cce3, clobbers = "eax, edx, eflags")]
pub fn log_append(ctx: &mut Ctx, a: u8, b: u8, c: u8) {
    let n = LOG_COUNT.get(ctx);
    let e = LOG_ENTRIES + n as u32 * 3;
    ctx.wr8(e, a);
    ctx.wr8(e + 1, b);
    ctx.wr8(e + 2, c);
    LOG_COUNT.set(ctx, n.wrapping_add(1));
}

/// Guest `0x45da13`: moves the offset word of `list` by `delta`: a negative one
/// is applied while the offset is not 0, a positive one while the offset plus 4 is below the
/// number of entries.
#[port(0x45da13, abi = "eax=list:List, edx=delta:u16", check = 0x19f7_c11e, clobbers = "eflags")]
pub fn scroll_offset(ctx: &mut Ctx, list: List, delta: u16) {
    let d = delta as i16;
    let cur = list.word_4(ctx);
    if cur != 0 && d < 0 {
        list.set_word_4(ctx, cur.wrapping_add(delta));
    }
    let cur = list.word_4(ctx);
    if (cur as i32 + 4) < list.len(ctx) as i32 && d > 0 {
        list.set_word_4(ctx, cur.wrapping_add(delta));
    }
}

/// Guest `0x45da4e`: which of the on-screen buttons the point `(x, y)` is on: 0-3 for the four in
/// a row (0x3a wide, 0x3c apart from x = 0x1f), 8 and 9 for the two at the sides, 0xffff for none.
/// The row sits at y 0x1a4 on a 640-wide screen, else 0x224.
#[port(0x45da4e, abi = "eax=x:u16, edx=y:u16 -> eax", check = 0x48ab_bde9, clobbers = "edx, eflags")]
pub fn button_at(ctx: &mut Ctx, x: u16, y: u16) -> u32 {
    let top: u32 = if ctx.rd16(VIEW_LIMITS) == 0x280 { 0x1a4 } else { 0x224 };
    let (x, y) = (x as u32, y as u32);
    let mut left = 0x1fu32;
    for i in 0..4 {
        if x >= (left & 0xffff) && (left & 0xffff) + 0x3a >= x && y >= top && top + 0x32 >= y {
            return i;
        }
        left += 0x3c;
    }
    if (8..=0x1e).contains(&x) && y >= top && y <= top + 0x34 {
        8
    } else if (0x110..=0x126).contains(&x) && y >= top && y <= top + 0x34 {
        9
    } else {
        0xffff
    }
}

/// Guest `0x45f618`: for each of the [`LOG_COUNT`] three-byte entries `(a, b, _)` of
/// [`LOG_ENTRIES`], rotates the palette colours (three bytes each) of [`PALETTE_ARG`] from
/// index `a` up to `b` one place down and puts the colour that was at `a` where the run ended
/// (index `b`, or `a` when `b <= a`), then sets the palette (`0x43ee31`, not ported).
#[port(0x45f618, abi = "", check = 0x476a_a541, clobbers = "eax, eflags")]
pub fn rotate_palette(ctx: &mut Ctx) {
    // The frame: 4 saved registers and 4 bytes of locals (the colour being moved).
    ctx.with_stack(0x14, |ctx, esp| {
        let mut i: u16 = 0;
        while (i as i16 as i32) < LOG_COUNT.get(ctx) as i32 {
            let e = LOG_ENTRIES + (i as i16 as i32 as u32).wrapping_mul(3);
            let (a, last) = (ctx.rd8(e) as u32, ctx.rd8(e + 1) as u32);
            let base = PALETTE_ARG.get(ctx);
            for k in 0..3 {
                let v = ctx.rd8(base.wrapping_add(a * 3 + k));
                ctx.wr8(esp + k, v);
            }
            let mut j: u16 = a as u16;
            while (j as u32) < last {
                let at = (j as u32) * 3;
                for k in 0..3 {
                    let base = PALETTE_ARG.get(ctx);
                    let v = ctx.rd8(base.wrapping_add(at + 3 + k));
                    ctx.wr8(base.wrapping_add(at + k), v);
                }
                j = j.wrapping_add(1);
            }
            let at = (j as u32) * 3;
            for k in 0..3 {
                let base = PALETTE_ARG.get(ctx);
                let v = ctx.rd8(esp + k);
                ctx.wr8(base.wrapping_add(at + k), v);
            }
            i = i.wrapping_add(1);
        }
        let eax = PALETTE_ARG.get(ctx);
        ctx.call(SET_PALETTE, Regs { eax, ..Regs::default() }, &[]);
    });
}
