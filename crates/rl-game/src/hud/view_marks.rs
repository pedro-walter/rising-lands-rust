//! The slot row of the bottom panel and the clan marks in the corner of the view (P3-026).

use crate::diplomacy;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::LOOP_FLAGS;
use crate::layout::map::{VIEW_H, VIEW_W};
use crate::layout::sprites::{DEFAULT_TABLE, DEFAULT_TABLE_DIRTY};
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::misc::bits;
use crate::players;
use crate::port::{Ctx, Mem, port};
use crate::sprites::{self, runs};
use rl_mem::Global;

/// The entry of [`DEFAULT_TABLE`] drawn highlighted by [`draw_slot_row`]. Role *unverified*.
pub const SLOT_HIGHLIGHT: Global<u16> = Global::new(0x496d4a);

/// The first word of an empty [`DEFAULT_TABLE`] entry, and the sprite of empty slot 0.
const EMPTY_SLOT: u16 = 0x29b1;

/// Word `w` (0-2) of entry `i` of [`DEFAULT_TABLE`].
fn slot(ctx: &Ctx, i: u32, w: u32) -> u16 {
    ctx.rd16(DEFAULT_TABLE + i * 6 + w * 2)
}

/// Guest `0x416f29`: when [`DEFAULT_TABLE_DIRTY`] is set, draws the slot row of the bottom panel
/// at y 0x223: an end cap from entry 8 at x 8, then entries 0-3 every 0x3c pixels from x 0x1f,
/// then an end cap from entry 9 at x 0x110. An empty entry (first word [`EMPTY_SLOT`]) draws its
/// own empty sprite; a full one a frame, its sprite one pixel right and two down, then by its
/// second word a shaded gauge (0, the third word as a percentage) or its third word as three
/// digits (2, leading zeros dropped). The entry at [`SLOT_HIGHLIGHT`] gets a highlight frame.
#[port(0x416f29, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn draw_slot_row(ctx: &mut Ctx) {
    if DEFAULT_TABLE_DIRTY.get(ctx) == 0 {
        return;
    }
    // Pushed registers plus the 0x28-byte frame; the digits go at its bottom.
    ctx.with_stack(0x40, |ctx, buf| draw_slots(ctx, buf));
}

fn draw_slots(ctx: &mut Ctx, buf: u32) {
    let cap = if slot(ctx, 8, 0) == EMPTY_SLOT {
        0x29b5
    } else if SLOT_HIGHLIGHT.get(ctx) == 8 {
        0x2a39
    } else {
        0x2a37
    };
    sprites::draw_clipped(ctx, 8, 0x223, cap, 0);
    for i in 0..4u16 {
        let col = 0x20 + 0x3c * i;
        let kind = slot(ctx, i as u32, 0);
        if kind == EMPTY_SLOT {
            sprites::draw_clipped(ctx, col - 1, 0x223, EMPTY_SLOT + i, 0);
        } else {
            sprites::draw_clipped(ctx, col - 1, 0x223, 0x29b7, 0);
            sprites::draw_clipped(ctx, col + 1, 0x225, kind, 0);
            match slot(ctx, i as u32, 1) {
                0 => {
                    let value = slot(ctx, i as u32, 2);
                    let q = (value as i32 * 0x2a) / 100;
                    let index = (0x2a1d - q) as u16;
                    runs::shade_c(ctx, col + 1, 0x225, index, 0);
                }
                2 => {
                    let value = slot(ctx, i as u32, 2);
                    bits::digits_of(ctx, buf, value);
                    let mut x = col + 0x15;
                    let mut leading = true;
                    for place in 0..3u32 {
                        let d = ctx.rd8(buf + 2 - place);
                        if d != 0 || !leading || place == 2 {
                            sprites::draw_clipped(ctx, x, 0x246, 0x2a22 + 2 * d as u16, 0);
                            leading = false;
                        }
                        x = x.wrapping_add(0xc);
                    }
                }
                _ => {}
            }
        }
        if i == SLOT_HIGHLIGHT.get(ctx) && slot(ctx, i as u32, 0) != EMPTY_SLOT {
            sprites::draw_clipped(ctx, col + 1, 0x225, 0x2a36, 0);
        }
    }
    let cap = if slot(ctx, 9, 0) == EMPTY_SLOT {
        0x29b6
    } else if SLOT_HIGHLIGHT.get(ctx) == 9 {
        0x2a3a
    } else {
        0x2a38
    };
    sprites::draw_clipped(ctx, 0x110, 0x223, cap, 0);
}

/// Guest `0x417581`: in the top right corner of the view, one pair of marks tinted in each
/// colour of clans 0-3 other than `clan`, 0x14 pixels apart from 0x50 left of the right edge,
/// for each clan `clan` counts as an ally, or that has its [`players::pair_flag`] set against it
/// (blinking: drawn while bit 0 of `tick / 10` is clear). The second mark of a pair animates
/// with the low 3 bits of [`LOOP_FLAGS`].
#[port(0x417581, abi = "eax=clan:u8", check = 0x0462_6e5f, clobbers = "eax, eflags")]
pub fn draw_clan_marks(ctx: &mut Ctx, clan: u8) {
    let y0 = VIEW_H.get(ctx).wrapping_sub(1).wrapping_shl(5);
    let mut x0 = VIEW_W.get(ctx).wrapping_sub(1).wrapping_shl(5).wrapping_sub(0x50);
    for other in 0..4u8 {
        if other != clan {
            let shown = diplomacy::allied(ctx, clan, other)
                || (players::pair_flag(ctx, clan, other) as u8 != 0 && (TICK_COUNTER.get(ctx) / 10) & 1 == 0);
            if shown {
                let off = (VIEW_OFFSET_BYTE.get(ctx) as i8 as u16).wrapping_shl(5);
                let (x, y) = (x0.wrapping_sub(off), y0.wrapping_sub(off));
                runs::draw_tinted(ctx, x, y, 0x2b13, 1, other);
                let frame = (LOOP_FLAGS.get(ctx) & 7) as u16 + 0x2b14;
                let off = (VIEW_OFFSET_BYTE.get(ctx) as i8 as u16).wrapping_shl(5);
                let (x, y) = (x0.wrapping_sub(off), y0.wrapping_sub(off));
                runs::draw_tinted(ctx, x, y, frame, 1, other);
            }
        }
        x0 = x0.wrapping_add(0x14);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::{FlatBackend, pixel, sprite_screen};

    #[test]
    fn slot_row_draws_entries_by_mode() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        sprite_screen(&mut ctx, 0x2900..0x2a50);
        let set = |ctx: &mut Ctx, i: u32, w: [u16; 3]| {
            for (k, v) in w.into_iter().enumerate() {
                ctx.wr16(DEFAULT_TABLE + i * 6 + k as u32 * 2, v);
            }
        };
        for i in 0..10 {
            set(&mut ctx, i, [EMPTY_SLOT, 1, 0]);
        }
        // Nothing while the table is clean.
        draw_slot_row(&mut ctx);
        assert_eq!(pixel(&ctx, 8, 0x223), 0);
        DEFAULT_TABLE_DIRTY.set(&mut ctx, 1);
        set(&mut ctx, 1, [0x2901, 2, 105]);
        set(&mut ctx, 2, [0x2902, 0, 50]);
        set(&mut ctx, 8, [0x2903, 1, 0]);
        SLOT_HIGHLIGHT.set(&mut ctx, 1);
        draw_slot_row(&mut ctx);
        // Caps: entry 8 full and not highlighted, entry 9 empty.
        assert_eq!(pixel(&ctx, 8, 0x223), 0x37);
        assert_eq!(pixel(&ctx, 0x110, 0x223), 0xb6);
        // Slot 0 empty, slot 1 a frame, then the highlight over its sprite.
        assert_eq!(pixel(&ctx, 0x1f, 0x223), 0xb1);
        assert_eq!(pixel(&ctx, 0x5b, 0x223), 0xb7);
        assert_eq!(pixel(&ctx, 0x5d, 0x225), 0x36);
        // Its value 105 as "1", "0", "5" (no leading zero to drop).
        let digits: Vec<u8> = (0..3).map(|k| pixel(&ctx, 0x5c + 0x15 + k * 0xc, 0x246)).collect();
        assert_eq!(digits, [0x24, 0x22, 0x2c]);
        // Slot 2: a gauge shaded over the sprite (50% is 21 steps down from 0x2a1d).
        assert_eq!(pixel(&ctx, 0x99, 0x225), 0x02 ^ 0x80);
    }

    #[test]
    fn clan_marks_for_allies_and_blinking_pairs() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        sprite_screen(&mut ctx, 0x2b10..0x2b20);
        VIEW_W.set(&mut ctx, 20);
        VIEW_H.set(&mut ctx, 10);
        // Clan 0 allied with clan 2; the pair flag of (0, 3) set.
        crate::layout::players::PLAYERS_PTR.set(&mut ctx, 0x0090_0000);
        crate::layout::players::player(&ctx, 0).set_ally_mask(&mut ctx, 1 << 2);
        ctx.wr32(crate::layout::players::PAIR_FLAGS + 3 * 4, 1);
        draw_clan_marks(&mut ctx, 0);
        let (x0, y) = (19 * 32 - 0x50, 9 * 32);
        let mark = |ctx: &Ctx, other: u32| pixel(ctx, x0 + 0x14 * other, y);
        assert_eq!([mark(&ctx, 1), mark(&ctx, 2), mark(&ctx, 3)], [0, 0x14, 0x14]);
        // Ten ticks later clan 3's marks are off.
        for i in 0..800 * 600 / 4 {
            ctx.wr32(crate::port::testing::SCREEN + i * 4, 0);
        }
        TICK_COUNTER.set(&mut ctx, 10);
        draw_clan_marks(&mut ctx, 0);
        assert_eq!([mark(&ctx, 2), mark(&ctx, 3)], [0x14, 0]);
    }
}
