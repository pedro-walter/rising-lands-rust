//! The screen slots ([`crate::layout::misc::Slot`]): four values per slot, the rectangle of one
//! part of the screen (a panel, a bar or a button), filled by `0x471830` for each screen layout.

use super::util::{set_slot, set_slot_range};
use crate::layout::map::{VIEW_H, VIEW_LIMIT_0, VIEW_LIMIT_1, VIEW_W};
use crate::layout::misc::GAUGE_BY_MINIMAP;
use crate::layout::trade::FLAG_4E2E7C;
use crate::layout::units::LIST_OWNER;
use crate::layout::video::VIEW_OFFSET_BYTE;
use crate::misc::bits::list_count;
use crate::port::{Ctx, Mem, port};
use crate::{campaign, messages, minimap, players, trade, window};

/// The slots 1 to 3 of the fixed layouts, as `(a, b, c, d)`.
const FIRST_SLOTS: [[u16; 4]; 3] =
    [[0x192, 0x1e6, 0x1e0, 0x223], [0x1fa, 0x1d9, 0x243, 0x22b], [0x26c, 0x1d7, 0x2b3, 0x234]];
/// Slot 4 of the fixed layouts when the campaign is at mission 7 or later (else it is empty).
const SLOT_4: [u16; 4] = [0x2d7, 0x1d4, 0x308, 0x221];

fn put(ctx: &mut Ctx, index: u16, [a, b, c, d]: [u16; 4]) {
    set_slot(ctx, index, a, b, c, d);
}

/// The slot of a part that is hidden: empty, with the corner at 1.
const HIDDEN: [u16; 4] = [0, 0, 1, 1];

/// Slots 1 to 3 of the fixed layouts.
fn first_slots(ctx: &mut Ctx) {
    for (i, s) in FIRST_SLOTS.into_iter().enumerate() {
        put(ctx, i as u16 + 1, s);
    }
}

/// The last two slots of the fixed layouts, 7 and 8, and the slot range 1 to 8.
fn last_slots(ctx: &mut Ctx, slot_7: [u16; 4]) {
    put(ctx, 7, slot_7);
    put(ctx, 8, [0x42, 0x2d, 0x7e, 0x57]);
    set_slot_range(ctx, 1, 8);
}

/// Slot `index` as the rectangle (position and size) that the two ports write at the four words
/// of the frame: x, y, x + width, y + height.
fn rect_slot(ctx: &mut Ctx, index: u16, position: fn(&mut Ctx, u32, u32), size: fn(&mut Ctx, u32, u32)) {
    // The frame: 2 saved registers and 0x18 bytes of locals.
    let s = ctx.with_stack(0x20, |ctx, esp| {
        position(ctx, esp + 8, esp + 0xc);
        size(ctx, esp + 4, esp);
        let (x, y) = (ctx.rd16(esp + 8), ctx.rd16(esp + 0xc));
        let (w, h) = (ctx.rd16(esp + 4), ctx.rd16(esp));
        [x, y, x.wrapping_add(w), y.wrapping_add(h)]
    });
    put(ctx, index, [s[0], s[1], s[2], s[3]]);
}

/// The overlay of the gauge, slot 0xa: the minimap rectangle when [`GAUGE_BY_MINIMAP`] is set,
/// else hidden. The rectangle is stored as `(a, b, c, d)` = (x, y, x + w, y + h).
fn gauge_slot(ctx: &mut Ctx) {
    if GAUGE_BY_MINIMAP.get(ctx) != 0 {
        rect_slot(ctx, 0xa, minimap::position, minimap::size);
    } else {
        put(ctx, 0xa, HIDDEN);
    }
}

/// The trade flag of the clan that owns the lists ([`FLAG_4E2E7C`] of its partner or itself).
fn trade_flag(ctx: &mut Ctx) -> u8 {
    // Fix C53: each of two players opens the screen for himself.
    let me = LIST_OWNER.get(ctx);
    if trade::network::between_players(ctx, me).is_some() {
        return FLAG_4E2E7C.get(ctx, me as u32);
    }
    let partner = trade::partner_or_self(ctx, LIST_OWNER.get(ctx));
    ctx.rd8(FLAG_4E2E7C.addr + partner as u32)
}

/// Guest `0x471830`: fills the screen slots for layout `mode`: 4, the fixed layout of eight
/// slots; 3, a column of one slot per list entry; 2, the fixed layout of the campaign
/// (slots 5 to 7 differ, slot 4 only from mission 7); 1, the layout that follows the view size
/// ([`VIEW_LIMIT_0`], [`VIEW_LIMIT_1`], [`VIEW_W`], [`VIEW_H`], the signed scroll byte
/// [`VIEW_OFFSET_BYTE`]): nine border slots, the gauge overlay (slot 0xa), the trade overlay
/// (0x1a, from the trade flag: 1 and 2 a bar at the bottom, 3 the window rectangle), the message
/// bar (0x1b), one slot per clan that the list owner has a pair flag with (0x1c to 0x1f) and the
/// slot 0xb. Any other mode does nothing. The slot range is then set (1 to 8; 1 to 0x1f for mode 1;
/// 1 to the entry count for mode 3).
#[port(0x471830, frame = 0x20, abi = "eax=mode:u16", check = 0x1cc3_6644, clobbers = "eax, edx, ebx, ecx, eflags")]
pub fn layout_slots(ctx: &mut Ctx, mode: u16) {
    match mode.wrapping_sub(1) {
        3 => {
            first_slots(ctx);
            put(ctx, 4, SLOT_4);
            put(ctx, 5, [0x121, 0x15b, 0x14f, 0x178]);
            put(ctx, 6, [0x10e, 0xdf, 0x121, 0xf5]);
            last_slots(ctx, [0x12b, 0xdf, 0x141, 0xf5]);
        }
        2 => {
            let count = list_count(ctx);
            let (limit, mut pos, mut i) = (VIEW_LIMIT_0.get(ctx), 0x11eu32, 0u8);
            while (i as i32) < count as i32 {
                let d = pos.wrapping_add(0x14) as u16;
                put(ctx, (i as u16).wrapping_add(1), [0, pos as u16, limit, d]);
                pos = pos.wrapping_add(0x19);
                i = i.wrapping_add(1);
            }
            // (the original jumps past the load of 8 into EDX: the range ends at the entry count)
            set_slot_range(ctx, 1, count);
        }
        1 => {
            first_slots(ctx);
            if campaign::mission(ctx).0 as i32 >= 7 {
                put(ctx, 4, SLOT_4);
            } else {
                put(ctx, 4, [0, 0, 0, 1]);
            }
            put(ctx, 5, [0x122, 0x200, 0x14e, 0x21c]);
            put(ctx, 6, [0x10e, 0xa2, 0x121, 0xb6]);
            last_slots(ctx, [0x12b, 0xa2, 0x141, 0xb6]);
        }
        0 => view_layout(ctx),
        _ => {}
    }
}

/// Mode 1 of [`layout_slots`], the layout that follows the view.
fn view_layout(ctx: &mut Ctx) {
    let (l0, l1) = (VIEW_LIMIT_0.get(ctx), VIEW_LIMIT_1.get(ctx));
    put(ctx, 1, [0, 0, 1, 1]);
    put(ctx, 2, [2, 0, l0.wrapping_sub(3), 1]);
    put(ctx, 3, [l0.wrapping_sub(2), 0, l0.wrapping_sub(1), 1]);
    put(ctx, 4, [l0.wrapping_sub(2), 2, l0.wrapping_sub(1), l1.wrapping_sub(3)]);
    put(ctx, 5, [l0.wrapping_sub(2), l1.wrapping_sub(2), l0.wrapping_sub(1), l1.wrapping_sub(1)]);
    put(ctx, 6, [2, l1.wrapping_sub(2), l0.wrapping_sub(3), l1.wrapping_sub(1)]);
    put(ctx, 7, [0, l1.wrapping_sub(2), 1, l1.wrapping_sub(1)]);
    put(ctx, 8, [0, 2, 2, l1.wrapping_sub(3)]);
    put(ctx, 9, [0, 0, 0, 0]);
    // The view is 0x280 pixels wide: the overlays are not shifted by the scroll byte.
    let wide = l0 == 0x280;
    gauge_slot(ctx);
    // (the view values are read only where the original reads them)
    let scroll = |ctx: &Ctx| VIEW_OFFSET_BYTE.get(ctx) as i8 as i16 as u16;
    let flag = trade_flag(ctx);
    if flag == 1 || flag == 2 {
        let h = VIEW_H.get(ctx);
        let o5 = if wide { 0 } else { scroll(ctx).wrapping_shl(5) };
        let bottom = h.wrapping_shl(5).wrapping_sub(1).wrapping_sub(o5);
        let top = h.wrapping_sub(1).wrapping_shl(5).wrapping_sub(o5);
        put(ctx, 0x1a, [o5.wrapping_add(0x2d), top, o5.wrapping_add(0x4c), bottom]);
    } else if flag == 3 {
        rect_slot(ctx, 0x1a, window::rect_position, window::rect_size);
    } else {
        put(ctx, 0x1a, HIDDEN);
    }
    if messages::pending(ctx) as u8 != 0 {
        let (off, h) = (scroll(ctx), VIEW_H.get(ctx));
        let o5 = off.wrapping_shl(5);
        put(
            ctx,
            0x1b,
            [
                o5,
                h.wrapping_sub(1).wrapping_sub(off).wrapping_shl(5),
                o5.wrapping_add(0x2d),
                h.wrapping_sub(off).wrapping_shl(5),
            ],
        );
    } else {
        put(ctx, 0x1b, HIDDEN);
    }
    for i in 0..4u8 {
        let owner = LIST_OWNER.get(ctx);
        if i == owner || players::pair_flag(ctx, owner, i) as u8 == 0 {
            put(ctx, i as u16 + 0x1c, HIDDEN);
        } else {
            let (o5, w, h) = (scroll(ctx).wrapping_shl(5), VIEW_W.get(ctx), VIEW_H.get(ctx));
            let a = w.wrapping_sub(1).wrapping_shl(5).wrapping_sub(0x50).wrapping_add(i as u16 * 0x14).wrapping_sub(o5);
            let b = h.wrapping_sub(1).wrapping_shl(5).wrapping_sub(o5);
            let d = h.wrapping_shl(5).wrapping_sub(1).wrapping_sub(o5);
            put(ctx, i as u16 + 0x1c, [a, b, a.wrapping_add(0x13), d]);
        }
    }
    let h = VIEW_H.get(ctx);
    put(ctx, 0xb, [0, h.wrapping_shl(5), l0, l1]);
    set_slot_range(ctx, 1, 0x1f);
}

#[cfg(test)]
#[path = "slots_tests.rs"]
mod tests;
