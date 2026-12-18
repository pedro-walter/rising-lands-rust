//! The slot row of the bottom panel and the clan marks in the corner of the view (P3-026, P3-027).

use crate::buildings;
use crate::diplomacy;
use crate::economy::stock;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::LOOP_FLAGS;
use crate::layout::map::{VIEW_H, VIEW_W};
use crate::layout::sprites::{DEFAULT_TABLE, DEFAULT_TABLE_DIRTY};
use crate::layout::units::LIST_OWNER;
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::misc::bits;
use crate::players;
use crate::port::{Ctx, Mem, port};
use crate::sections;
use crate::sprites::{self, runs};
use crate::units;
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

/// Sets entry `i` of [`DEFAULT_TABLE`] to `(sprite, mode, value)`, raising [`DEFAULT_TABLE_DIRTY`]
/// if any of the three words changes.
fn set_slot(ctx: &mut Ctx, i: u32, sprite: u16, mode: u16, value: u16) {
    if slot(ctx, i, 0) != sprite || slot(ctx, i, 1) != mode || slot(ctx, i, 2) != value {
        DEFAULT_TABLE_DIRTY.set(ctx, 1);
    }
    let e = DEFAULT_TABLE + i * 6;
    ctx.wr16(e, sprite);
    ctx.wr16(e + 2, mode);
    ctx.wr16(e + 4, value);
}

/// Guest `0x45dbd0`: fills the slot row [`draw_slot_row`] draws from the action list at `list`
/// (a word count at +0, a word end at +2, a word first shown at +4, then words at +6 whose low
/// byte is an item, and from +0x42 one kind byte per item), for a selection of building type
/// `kind` and unit or building `id`.
///
/// Entry 8 (scroll back) is `0x29b1` when the list starts at 0, else `0x29cf`; entry 9 (scroll
/// forward) is `0x29cf` while `first + 4 < count`, else `0x29b1`. Then items `first..end` fill
/// entries 0-3 by their kind (`0x45dbb0` table); kinds 1, 5, above 7, and kind 4 for a `kind`
/// other than 1 or 3, leave their entry untouched but use it up. Entries after the last item are
/// set empty. Every set entry raises [`DEFAULT_TABLE_DIRTY`] if it changes.
#[port(
    0x45dbd0,
    abi = "eax=list:u32, edx=kind:u8, ebx=id:u16",
    check = 0xff08_4a8f,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn fill_slot_row(ctx: &mut Ctx, list: u32, kind: u8, id: u16) {
    // Four pushed registers and the 0xa0-byte frame; the cost words go at +4, +0x38 and +0x5c.
    ctx.with_stack(0xb0, |ctx, frame| fill_slots(ctx, frame, list, kind, id));
}

fn fill_slots(ctx: &mut Ctx, frame: u32, list: u32, kind: u8, id: u16) {
    let (p0, p1, p2) = (frame + 4, frame + 0x38, frame + 0x5c);
    let count = ctx.rd16(list);
    let end = ctx.rd16(list + 2);
    let first = ctx.rd16(list + 4);
    set_slot(ctx, 8, if first == 0 { 0x29b1 } else { 0x29cf }, 1, 0);
    let forward = (first as u32 + 4) < count as u32;
    set_slot(ctx, 9, if forward { 0x29cf } else { 0x29b1 }, 1, 0);
    // The item index is a dword counter used as a word.
    let mut index = first as u32;
    let mut i = 0u32;
    loop {
        let n = index as u16;
        if n >= end {
            for j in i..4 {
                set_slot(ctx, j, EMPTY_SLOT, 1, 0);
            }
            return;
        }
        let at = list + 6 + n as u32 * 2;
        let item = ctx.rd8(at);
        let base = item as u16;
        let owner = |ctx: &Ctx| LIST_OWNER.get(ctx);
        match ctx.rd8(list + 0x42 + n as u32) {
            0x0 => set_slot(ctx, i, EMPTY_SLOT, 1, 0),
            0x2 => {
                let sprite = ctx.rd16(at).wrapping_add(0x29f0);
                set_slot(ctx, i, sprite, 1, 0);
            }
            0x3 => {
                let sprite = base + 0x29b9;
                if kind == 3 && buildings::slot_training(ctx, owner(ctx)) as u8 != 0 {
                    set_slot(ctx, i, sprite, 0, 0);
                } else {
                    buildings::type_fields(ctx, item, p0, p1, p2);
                    let ok = can_afford(ctx, p0, p1, 0, owner(ctx));
                    set_slot(ctx, i, sprite, ok as u16, 0);
                }
            }
            0x4 => {
                let sprite = base + 0x29ea;
                match kind {
                    1 => {
                        let have = units::ops::byte_da(ctx, id) as u8;
                        let need = sections::mana_reg(ctx, item) as u8;
                        set_slot(ctx, i, sprite, (have >= need) as u16, 0);
                    }
                    3 => {
                        if buildings::slot_tag_is(ctx, item, owner(ctx)) as u8 != 0 {
                            let value = buildings::slot_building_value(ctx, item, owner(ctx)) as u16;
                            set_slot(ctx, i, sprite, 0, value);
                        } else if buildings::slot_training(ctx, owner(ctx)) as u8 != 0 {
                            set_slot(ctx, i, sprite, 0, 0);
                        } else {
                            sections::costs(ctx, item, p0, p1, p2);
                            let ok = can_afford(ctx, p0, p1, 0, owner(ctx));
                            set_slot(ctx, i, sprite, ok as u16, 0);
                        }
                    }
                    _ => {}
                }
            }
            0x6 => {
                // Item 0x19 shows the sprite of item 0x12.
                let shown = if item == 0x19 { 0x12 } else { base };
                let sprite = shown + 0x29cf;
                if buildings::slot_tag_is_2(ctx, item, owner(ctx)) as u8 != 0 {
                    let value = buildings::slot_building_value(ctx, item, owner(ctx)) as u16;
                    set_slot(ctx, i, sprite, 0, value);
                } else if buildings::slot_training(ctx, owner(ctx)) as u8 != 0 {
                    set_slot(ctx, i, sprite, 0, 0);
                } else {
                    units::records::stat_words_out(ctx, item, p0, p1, p2);
                    let metal = ctx.rd16(p2);
                    let ok = can_afford(ctx, p0, p1, metal, owner(ctx));
                    set_slot(ctx, i, sprite, ok as u16, 0);
                }
            }
            0x7 => {
                let sprite = base + 0x29e2;
                let busy =
                    kind == 1 && units::kind(ctx, id).0 & 0xff == 0xe && units::ops::byte_da(ctx, id) & 0xff == 0;
                set_slot(ctx, i, sprite, !busy as u16, 0);
            }
            _ => {}
        }
        i += 1;
        if i == 4 {
            return;
        }
        index = index.wrapping_add(1);
    }
}

/// [`stock::can_afford`] on the food and stone words at `p_food` and `p_stone`.
fn can_afford(ctx: &mut Ctx, p_food: u32, p_stone: u32, metal: u16, owner: u8) -> bool {
    let food = ctx.rd16(p_food);
    let stone = ctx.rd16(p_stone);
    stock::can_afford(ctx, food, stone, metal, owner)
}

/// Guest `0x417581`: in the top right corner of the view, one pair of marks tinted in each
/// colour of clans 0-3 other than `clan`, 0x14 pixels apart from 0x50 left of the right edge,
/// for each clan `clan` counts as an ally, or that has its [`players::pair_flag`] set against it
/// (blinking: drawn while bit 0 of `tick / 10` is clear). The second mark of a pair animates
/// with the low 3 bits of [`LOOP_FLAGS`].
#[port(0x417581, frame = 0x20, abi = "eax=clan:u8", check = 0x0462_6e5f, clobbers = "eax, eflags")]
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

/// The kind of slot row last filled by [`fill_slot_row_for_owner`]: 0 for a single unit group,
/// 1 for a building, 0xff for none. Role *unverified*.
pub const SLOT_ROW_MODE: Global<u8> = Global::new(0x496d48);

/// Guest `0x45e944`: fills the slot row for the view's owner. With exactly one unit group on its
/// list, the mode is 0 and the row is filled from that group's record (kind 1, its first slot).
/// Else with a building selected the mode is 1 and the row is filled from the building type's
/// table (kind 3). Else the mode is 0xff and all ten entries are set empty (`0x29b1`, 1, 0).
#[port(0x45e944, frame = 0x18, abi = "", check = 0x0c62_7af7, clobbers = "eax, eflags")]
pub fn fill_slot_row_for_owner(ctx: &mut Ctx) {
    let owner = LIST_OWNER.get(ctx);
    if crate::lists::len_reg(ctx, owner) as u16 == 1 {
        SLOT_ROW_MODE.set(ctx, 0);
        if crate::lists::len_reg(ctx, owner) as u16 == 1 {
            let slot = crate::lists::first_slot_reg(ctx, owner) as u16;
            let list = units::ops::group_record_of(ctx, slot);
            fill_slot_row(ctx, list, 1, slot);
        }
        return;
    }
    if buildings::selected(ctx, owner) != 0xffff {
        let id = buildings::selected(ctx, owner);
        let kind = buildings::kind(ctx, id) as u8;
        let list = buildings::table_addr(ctx, kind, owner);
        fill_slot_row(ctx, list, 3, 0xffff);
        SLOT_ROW_MODE.set(ctx, 1);
        return;
    }
    for i in 0..10 {
        set_slot(ctx, i, EMPTY_SLOT, 1, 0);
    }
    SLOT_ROW_MODE.set(ctx, 0xff);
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

    #[test]
    fn slot_row_caps_follow_the_highlight_and_the_mode_is_ignored_when_unknown() {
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
        DEFAULT_TABLE_DIRTY.set(&mut ctx, 1);
        // Both end caps are empty even when highlighted.
        SLOT_HIGHLIGHT.set(&mut ctx, 8);
        draw_slot_row(&mut ctx);
        assert_eq!(pixel(&ctx, 8, 0x223), 0xb5);
        assert_eq!(pixel(&ctx, 0x110, 0x223), 0xb6);
        // Highlighted full caps, then a full but unhighlighted forward cap.
        set(&mut ctx, 8, [0x2903, 1, 0]);
        set(&mut ctx, 9, [0x2904, 1, 0]);
        SLOT_HIGHLIGHT.set(&mut ctx, 9);
        draw_slot_row(&mut ctx);
        assert_eq!((pixel(&ctx, 8, 0x223), pixel(&ctx, 0x110, 0x223)), (0x37, 0x3a));
        SLOT_HIGHLIGHT.set(&mut ctx, 1);
        draw_slot_row(&mut ctx);
        assert_eq!(pixel(&ctx, 0x110, 0x223), 0x38);
        // A full slot with an unknown mode still draws its sprite but no gauge or digits.
        set(&mut ctx, 0, [0x2901, 1, 0]);
        draw_slot_row(&mut ctx);
        assert_eq!(pixel(&ctx, 0x21, 0x225), 0x01);
    }

    fn put_list(ctx: &mut Ctx, at: u32, first: u16, end: u16, items: &[(u8, u16)]) {
        ctx.wr16(at, items.len() as u16);
        ctx.wr16(at + 2, end);
        ctx.wr16(at + 4, first);
        for (i, &(kind, item)) in items.iter().enumerate() {
            ctx.wr16(at + 6 + i as u32 * 2, item);
            ctx.wr8(at + 0x42 + i as u32, kind);
        }
    }

    #[test]
    fn slot_row_fills_every_action_kind_for_a_plain_selection() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        LIST_OWNER.set(&mut ctx, 0);
        let list = 0x0060_0000;
        put_list(&mut ctx, list, 0, 5, &[(0, 0), (2, 3), (3, 7), (4, 12), (7, 3), (9, 1)]);
        // Kind 0: kind 3 costs, kind 4 skipped, kind 7 idle, kind 9 ignored; the fifth entry stops.
        fill_slot_row(&mut ctx, list, 0, 0);
        assert_eq!((ctx.rd16(DEFAULT_TABLE + 8 * 6), ctx.rd16(DEFAULT_TABLE + 9 * 6)), (0x29b1, 0x29cf));
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 2 * 6), 7 + 0x29b9);
        // Kind 4 with a unit selection: the gaps filled, the mana check, kind 6 item 0x19 and kind 7.
        setup_plain_kind1(&mut ctx);
        put_list(&mut ctx, list, 0, 3, &[(6, 0x19), (4, 1), (7, 3)]);
        fill_slot_row(&mut ctx, list, 1, 2);
        assert_eq!((ctx.rd16(DEFAULT_TABLE + 8 * 6), ctx.rd16(DEFAULT_TABLE + 9 * 6)), (0x29b1, 0x29b1));
        assert_eq!(ctx.rd16(DEFAULT_TABLE), 0x12 + 0x29cf);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 6), 1 + 0x29ea);
        // A later first entry sets both arrows; entries after the end are filled empty.
        put_list(&mut ctx, list, 2, 3, &[(0, 0), (0, 0), (2, 5), (0, 0), (0, 0)]);
        ctx.wr16(list, 8);
        fill_slot_row(&mut ctx, list, 0, 0);
        assert_eq!((ctx.rd16(DEFAULT_TABLE + 8 * 6), ctx.rd16(DEFAULT_TABLE + 9 * 6)), (0x29cf, 0x29cf));
        assert_eq!(ctx.rd16(DEFAULT_TABLE), 5 + 0x29f0);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 6), EMPTY_SLOT);
        // Four entries left after the first: no forward arrow.
        put_list(&mut ctx, list, 0, 1, &[(0, 0), (0, 0), (0, 0), (0, 0)]);
        fill_slot_row(&mut ctx, list, 0, 0);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 9 * 6), 0x29b1);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 6), EMPTY_SLOT);
    }

    fn setup_plain_kind1(ctx: &mut Ctx) {
        let units = 0x0080_0000;
        crate::layout::units::UNITS_PTR.set(ctx, units);
        ctx.wr8(units + 2 * 0x114, 1);
        ctx.wr8(units + 2 * 0x114 + 1, 0xe);
    }

    #[test]
    fn slot_row_fills_building_actions_with_tag_training_and_costs() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let list = 0x0060_0000;
        let b = crate::layout::buildings::Building::at(0);
        LIST_OWNER.set(&mut ctx, 0);
        crate::layout::buildings::CLAN_BUILDING.set(&mut ctx, 0, 0);
        b.set_tag(&mut ctx, 21);
        put_list(&mut ctx, list, 0, 2, &[(4, 21), (6, 22)]);
        fill_slot_row(&mut ctx, list, 3, 0xffff);
        assert_eq!(ctx.rd16(DEFAULT_TABLE), 21 + 0x29ea);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 6), 22 + 0x29cf);
        // Training in progress: kind 3 shows its training sprite, kind 4 and 6 are busy.
        b.set_training_progress(&mut ctx, 1);
        put_list(&mut ctx, list, 0, 3, &[(3, 7), (4, 5), (6, 6)]);
        fill_slot_row(&mut ctx, list, 3, 0);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 2), 0);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 6), 5 + 0x29ea);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 12), 6 + 0x29cf);
        // Idle building with no matching tag: costs are checked for each kind.
        b.set_training_progress(&mut ctx, 0);
        b.set_tag(&mut ctx, 0xff);
        put_list(&mut ctx, list, 0, 3, &[(3, 2), (4, 3), (6, 4)]);
        fill_slot_row(&mut ctx, list, 3, 0);
        assert_eq!(ctx.rd16(DEFAULT_TABLE), 2 + 0x29b9);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 6), 3 + 0x29ea);
        assert_eq!(ctx.rd16(DEFAULT_TABLE + 12), 4 + 0x29cf);
    }
}
