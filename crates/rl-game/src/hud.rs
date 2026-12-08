//! Digit counters of the interface, drawn with the sprite blit (P3-014).

use crate::misc::bits;
use crate::port::{Ctx, Mem, port};
use crate::sprites;
use rl_mem::Global;

/// The stockpile table (`0x4e2ea8`, `clan * 4 + kind`, eight bytes each); the draw routine
/// reads the word at +4 and the flag byte at +6 of an entry.
const STOCKPILE: u32 = 0x4e2ea8;
/// The sprite of a digit `d` is `DIGIT_BASE + 2 * d` (`0x2a22`).
const DIGIT_BASE: u32 = 0x2a21;
/// A blank the width of a digit.
const BLANK: u16 = 0x2a21;
/// The small mark drawn above a counter for each thousand.
const THOUSAND_MARK: u16 = 0x2a3c;

/// Guest `0x417f38`: draws the four-digit counter of the stockpile entry of (`clan`, `kind`) at
/// (`x`, `y`), 12 pixels per digit. The four digits come from the word at +4 of the entry; the
/// flag byte at +6 gives one bit per place (bit 3 for the thousands), which picks the second
/// sprite of the digit. Leading zeros are drawn as blanks (the thousands place is left empty)
/// unless the place's bit is set; the thousands place is drawn as that many small marks (at most
/// four) 9 pixels above, 8 pixels apart.
#[port(
    0x417f38,
    frame = 0x30,
    abi = "eax=x:u16, edx=y:u16, ebx=kind:u8, ecx=clan:u16",
    check = 0x0d9f_df44,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_stock_counter(ctx: &mut Ctx, x: u16, y: u16, kind: u8, clan: u16) {
    let idx = (clan as u32).wrapping_mul(4).wrapping_add(kind as u32);
    let entry = STOCKPILE.wrapping_add(idx.wrapping_mul(8));
    let value = ctx.rd16(entry + 4);
    let digits = ctx.with_stack(8, |ctx, buf| {
        bits::digits_of(ctx, buf, value);
        [ctx.rd8(buf), ctx.rd8(buf + 1), ctx.rd8(buf + 2), ctx.rd8(buf + 3)]
    });
    let mut x = x;
    let mut leading = true;
    for i in 0..4u16 {
        let flags = ctx.rd8(entry + 6);
        let bit = bits::get_bit(ctx, flags, 3 - i as u8);
        let digit = digits[3 - i as usize];
        if digit != 0 || !leading || i == 3 || bit != 0 {
            if i == 0 {
                let mut sx = x.wrapping_add(12);
                let mut n = 0u32;
                while n < digits[3] as u32 && n < 4 {
                    sprites::draw_clipped(ctx, sx, y.wrapping_sub(9), THOUSAND_MARK, 0);
                    sx = sx.wrapping_add(8);
                    n += 1;
                }
            } else {
                let sprite = (DIGIT_BASE + digit as u32 * 2 + bit as u32 + 1) as u16;
                sprites::draw_clipped(ctx, x, y, sprite, 0);
            }
            leading = false;
        } else if i != 0 {
            sprites::draw_clipped(ctx, x, y, BLANK, 0);
        }
        x = x.wrapping_add(12);
    }
}

/// Guest `0x4180d8`: draws the number `value` at (`x`, `y`) as up to four digit sprites, 12 pixels
/// apart. Leading zeros are dropped, the first two places without taking up room, the third as a
/// blank.
#[port(
    0x4180d8,
    frame = 0x18,
    abi = "eax=x:u16, edx=y:u16, ebx=value:u16",
    check = 0x5c7d_82a7,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn draw_number(ctx: &mut Ctx, x: u16, y: u16, value: u16) {
    let digits = ctx.with_stack(8, |ctx, buf| {
        bits::digits_of(ctx, buf, value);
        [ctx.rd8(buf), ctx.rd8(buf + 1), ctx.rd8(buf + 2), ctx.rd8(buf + 3)]
    });
    let mut x = x;
    let mut leading = true;
    for i in 0..4usize {
        let digit = digits[3 - i];
        if digit != 0 || !leading || i == 3 {
            let sprite = (DIGIT_BASE + 1 + digit as u32 * 2) as u16;
            sprites::draw_clipped(ctx, x, y, sprite, 0);
            x = x.wrapping_add(12);
            leading = false;
        } else if i != 0 && i != 1 {
            sprites::draw_clipped(ctx, x, y, BLANK, 0);
            x = x.wrapping_add(12);
        }
    }
}

/// The four counters of the panel drawn by `0x40f758` (roles *unverified*).
const PANEL_COUNTER_A: Global<u16> = Global::new(0x4e0612);
const PANEL_COUNTER_B: Global<u16> = Global::new(0x4e0614);
const PANEL_COUNTER_C: Global<u16> = Global::new(0x4e0616);
const PANEL_COUNTER_D: Global<u16> = Global::new(0x4e0618);

/// Guest `0x40f758`: draws the panel background (sprite 0x29b8) and up to two of its counters,
/// each an icon, a separator (0x2a45) and the number. The upper line shows counter D (icon
/// 0x2a46) when it is nonzero, and then nothing else; otherwise counter A (icon 0x2a43) when it
/// is nonzero. The lower line shows counter B (icon 0x2a44), else counter C (icon 0x2a42), when
/// nonzero.
#[port(0x40f758, frame = 0xc, abi = "", check = 0x6c2c_b899, clobbers = "eax, eflags")]
pub fn draw_panel_counters(ctx: &mut Ctx) {
    let line = |ctx: &mut Ctx, y: u16, icon: u16, value: u16| {
        sprites::draw_clipped(ctx, 0x12b, y, icon, 0);
        sprites::draw_clipped(ctx, 0x147, y + 4, 0x2a45, 0);
        draw_number(ctx, 0x148, y + 5, value);
    };
    sprites::draw_clipped(ctx, 0x12a, 0x223, 0x29b8, 0);
    let d = PANEL_COUNTER_D.get(ctx);
    if d != 0 {
        line(ctx, 0x224, 0x2a46, d);
        return;
    }
    let a = PANEL_COUNTER_A.get(ctx);
    if a != 0 {
        line(ctx, 0x224, 0x2a43, a);
    }
    let b = PANEL_COUNTER_B.get(ctx);
    if b != 0 {
        line(ctx, 0x23e, 0x2a44, b);
        return;
    }
    let c = PANEL_COUNTER_C.get(ctx);
    if c != 0 {
        line(ctx, 0x23e, 0x2a42, c);
    }
}

pub mod info;
pub mod panels;
pub mod view_marks;

#[cfg(test)]
mod tests;
