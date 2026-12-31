//! Digit counters of the interface, drawn with the sprite blit (P3-014).

use crate::layout::economy::StockEntry;
use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE};
use crate::misc::bits;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::sprites;
use rl_mem::Global;

/// The sprite of a digit `d` is `DIGIT_BASE + 2 * d` (`0x2a22`).
const DIGIT_BASE: u32 = 0x2a21;
/// A blank the width of a digit.
const BLANK: u16 = 0x2a21;
/// The small mark drawn above a counter for each thousand.
const THOUSAND_MARK: u16 = 0x2a3c;

/// Where the game screen draws the counters of stock kinds 0 to 2.
pub const COUNTERS: [(u16, u16); 3] = [(0x1ec, 0x22d), (0x21c, 0x22d), (0x24c, 0x22d)];
/// The four thousand marks of a counter: 8 by 8 pixels each, side by side, from here on.
const MARKS_AT: (u16, u16) = (12, 0u16.wrapping_sub(9));
const MARKS_W: u32 = 32;
const MARKS_H: u32 = 8;

/// The bottom bar's own picture under the thousand marks of the three [`COUNTERS`] (fix C42). Not
/// state of the original's: it only draws, and is taken anew with each picture of the game screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkGround(pub [Vec<u8>; 3]);

/// The address of row `row` of the marks of a counter at (`x`, `y`) on the locked screen.
fn marks_row(ctx: &Ctx, (x, y): (u16, u16), row: u32) -> u32 {
    let (x, y) = (x.wrapping_add(MARKS_AT.0) as u32, y.wrapping_add(MARKS_AT.1) as u32);
    SCREEN_BUFFER.get(ctx).wrapping_add((y + row) * SCREEN_STRIDE.get(ctx)).wrapping_add(x)
}

/// With fix C42, keeps what the picture just painted on the locked back surface has under the marks.
pub fn keep_mark_ground(ctx: &mut Ctx) {
    if !ctx.rules().has(Fix::C42) {
        return;
    }
    let ground = COUNTERS.map(|at| {
        let mut pixels = vec![0; (MARKS_W * MARKS_H) as usize];
        for (row, line) in (0..).zip(pixels.chunks_mut(MARKS_W as usize)) {
            ctx.rd_bytes(marks_row(ctx, at, row), line);
        }
        pixels
    });
    ctx.state_mut().mark_ground = MarkGround(ground);
}

/// Puts the bar's picture back under the marks of the counter of `kind` at `at`, if it was kept.
fn restore_mark_ground(ctx: &mut Ctx, kind: u8, at: (u16, u16)) {
    let Some(pixels) = ctx.state().mark_ground.0.get(kind as usize).cloned() else { return };
    for (row, line) in (0..).zip(pixels.chunks(MARKS_W as usize)) {
        ctx.wr_bytes(marks_row(ctx, at, row), line);
    }
}

/// Guest `0x417f38`: draws the four-digit counter of the stockpile entry of (`clan`, `kind`) at
/// (`x`, `y`), 12 pixels per digit. The four digits come from [`StockEntry::shown`];
/// [`StockEntry::shown_bits`] gives one bit per place (bit 3 for the thousands), which picks the second
/// sprite of the digit. Leading zeros are drawn as blanks (the thousands place is left empty)
/// unless the place's bit is set; the thousands place is drawn as that many small marks (at most
/// four) 9 pixels above, 8 pixels apart. The original never takes a mark away, so they stay when the
/// stock drops; with fix C42 the bar's picture is put back before they are drawn.
#[port(
    0x417f38,
    frame = 0x30,
    abi = "eax=x:u16, edx=y:u16, ebx=kind:u8, ecx=clan:u16",
    check = 0x0d9f_df44,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_stock_counter(ctx: &mut Ctx, x: u16, y: u16, kind: u8, clan: u16) {
    let idx = (clan as u32).wrapping_mul(4).wrapping_add(kind as u32);
    let entry = StockEntry::at(idx);
    let value = entry.shown(ctx);
    let digits = ctx.with_stack(8, |ctx, buf| {
        bits::digits_of(ctx, buf, value);
        [ctx.rd8(buf), ctx.rd8(buf + 1), ctx.rd8(buf + 2), ctx.rd8(buf + 3)]
    });
    if ctx.rules().has(Fix::C42) {
        restore_mark_ground(ctx, kind, (x, y));
    }
    let mut x = x;
    let mut leading = true;
    for i in 0..4u16 {
        let flags = entry.shown_bits(ctx);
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
    if a == 0 && c == 0 {
        rally::draw_beside_row(ctx);
    }
}

pub mod info;
pub mod panels;
pub mod queue_row;
pub mod rally;
pub mod view_marks;

#[cfg(test)]
mod queue_row_tests;
#[cfg(test)]
mod rally_tests;
#[cfg(test)]
mod tests;
