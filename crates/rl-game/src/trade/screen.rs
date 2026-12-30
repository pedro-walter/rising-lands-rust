//! The barter screen drawn: the item rows of the offer and want sides, the stock rows, the
//! partner portrait, the ally flags, the hit zones with their hover texts, and the click test on
//! the stock row (P3-031). Role names are inferred from the callers and *unverified* in play.

use crate::diplomacy;
use crate::layout::buildings::LOOP_FLAGS;
use crate::layout::map::{SCROLL_X, SCROLL_Y, VIEW_LIMIT_0};
use crate::layout::trade::*;
use crate::layout::video::{RECT_X, RECT_Y, VIEW_OFFSET_BYTE};
use crate::layout::{Global, TICK_COUNTER};
use crate::misc::{self, util};
use crate::port::{Ctx, Mem, port};
use crate::sprites::{self, runs};
use crate::text;
use crate::trade::network;
use crate::units;

/// The pointer position the hover tests read: (x, y) as signed 32-bit values.
fn pointer(ctx: &Ctx) -> (i32, i32) {
    (SCROLL_X.get(ctx) as i32, SCROLL_Y.get(ctx) as i32)
}

/// Whether a stock kind with the amount `given` is shown in the row of `clan`: when the clan is
/// on side 0 it must be non-zero, on side 1 every kind is.
fn side_shows(ctx: &Ctx, clan: u32, given: u16) -> bool {
    let side = SIDE.get(ctx, clan);
    (given != 0 && side == 0) || side == 1
}

/// The rows of the stock kinds of the panel of `clan` (a panel state of 2): the frame, then
/// the sprite of each kind shown (3 pixels wider apart than its width, 0x35 + 8 a column) and a
/// shade over the picked one when the pick is on `pick_side`.
fn stock_panel(ctx: &mut Ctx, clan: u8, y_off: u16, frame: (u32, u32), pick_side: u8) {
    let c = clan as u32;
    if PANEL_STATE.get(ctx, c) != 2 {
        return;
    }
    let fx = ctx.rd16(frame.0);
    let fy = ctx.rd16(frame.1);
    let x = RECT_X.get(ctx).wrapping_add(fx);
    let y = RECT_Y.get(ctx).wrapping_add(fy);
    sprites::draw_clipped(ctx, x, y, 0x2afa, 0);
    let mut col: u8 = 0;
    for i in 0..3u8 {
        let given = ctx.rd16(GIVEN_STOCK + c * 6 + i as u32 * 2);
        if !side_shows(ctx, c, given) {
            continue;
        }
        let index = (i as u16).wrapping_add(0x29f0);
        let cx = RECT_X.get(ctx).wrapping_add(0x27).wrapping_add((col as u16) * 0x35).wrapping_add((col as u16) << 3);
        let cy = RECT_Y.get(ctx).wrapping_add(y_off);
        sprites::draw_clipped(ctx, cx, cy, index, 0);
        if PICK_KIND.get(ctx) == 2 && i == PICK_INDEX.get(ctx) && PICK_SIDE.get(ctx) == pick_side {
            runs::shade_b(ctx, cx, cy, index, 0);
        }
        col = col.wrapping_add(1);
    }
}

/// Guest `0x465569`: the stock row panel of the offer side of `clan`, `y_off` below the rectangle.
#[port(0x465569, frame = 0x24, abi = "eax=clan:u8, edx=y_off:u16", check = 0xd378_e8e5, clobbers = "eax, edx, eflags")]
pub fn draw_offer_stock(ctx: &mut Ctx, clan: u8, y_off: u16) {
    stock_panel(ctx, clan, y_off, (OWN_STOCK_X, OWN_STOCK_Y), 0);
}

/// Guest `0x4656c8`: the stock row panel of the want side of `clan` ([`draw_offer_stock`] with the
/// partner's frame and the picks on side 1).
#[port(0x4656c8, frame = 0x24, abi = "eax=clan:u8, edx=y_off:u16", check = 0xd378_e8e5, clobbers = "eax, edx, eflags")]
pub fn draw_want_stock(ctx: &mut Ctx, clan: u8, y_off: u16) {
    stock_panel(ctx, clan, y_off, (PARTNER_STOCK_X, PARTNER_STOCK_Y), 1);
}

/// The rows of the unit types given by `clan` (a panel state of 1) in the three boxes from the
/// `first` shown type on. Each drawn box has its sprite tinted for the clan (the 0x19th type has
/// its own), a shade over the picked one on `pick_side`, a hover zone that sets the hit counter
/// to the type's stats field address, and empty boxes are filled in. The shade is a column
/// further right than the sprite (0x3e a box against 0x3d), as in the original.
fn units_panel(ctx: &mut Ctx, clan: u8, y_off: u16, frame: (u32, u32), first: Global<u16>, pick_side: u8) {
    let c = clan as u32;
    if PANEL_STATE.get(ctx, c) != 1 {
        return;
    }
    let fx = ctx.rd16(frame.0);
    let fy = ctx.rd16(frame.1);
    let x = RECT_X.get(ctx).wrapping_add(fx);
    let y = RECT_Y.get(ctx).wrapping_add(fy);
    sprites::draw_clipped(ctx, x, y, 0x2af9, 0);
    let mut seen: u32 = 0;
    let mut col: u16 = 0;
    let mut k: u8 = 0;
    while k < 0x1a {
        if ctx.rd16(GIVEN_UNITS + c * 0x34 + k as u32 * 2) != 0 {
            // The first shown type is read at each given type, as the guest does.
            if seen as u16 == first.get(ctx) {
                let rx = RECT_X.get(ctx);
                let ry = RECT_Y.get(ctx).wrapping_add(y_off);
                let tx = rx.wrapping_add(0x27).wrapping_add(col.wrapping_mul(0x3d));
                let index = if k == 0x19 { 0x29e1 } else { (k as u16).wrapping_add(0x29cf) };
                runs::draw_tinted(ctx, tx, ry, index, 0, clan);
                if PICK_KIND.get(ctx) == 1 && k == PICK_INDEX.get(ctx) && PICK_SIDE.get(ctx) == pick_side {
                    let sx = rx.wrapping_add(0x27).wrapping_add(col.wrapping_mul(0x3e));
                    runs::shade_b(ctx, sx, ry, (k as u16).wrapping_add(0x29cf), 0);
                }
                let left = RECT_X.get(ctx) as i32 + (col as i32 + 1) * 6 + col as i32 * 0x38;
                let top = RECT_Y.get(ctx) as i32 + y_off as i32;
                let (mx, my) = pointer(ctx);
                if mx > left + 0x21 && my > top && mx < left + 0x59 && my < top + 0x30 {
                    let key = units::records::stats_field_addr(ctx, k);
                    misc::count_step(ctx, key, 0, 0xffff);
                }
                col = col.wrapping_add(1);
            } else {
                seen += 1;
            }
        }
        if col > 2 {
            break;
        }
        k += 1;
    }
    while col < 3 {
        let rx = RECT_X.get(ctx);
        let y0 = RECT_Y.get(ctx).wrapping_add(y_off);
        let x0 = rx.wrapping_add(0x27).wrapping_add(col.wrapping_mul(0x3d));
        sprites::fill_span_bytes(ctx, x0, y0, x0.wrapping_add(0x37), y0.wrapping_add(0x2f), 0x2a, 0);
        col = col.wrapping_add(1);
    }
}

/// Guest `0x46447d`: the unit rows of the offer side of `clan`, `y_off` below the rectangle.
#[port(0x46447d, frame = 0x3c, abi = "eax=clan:u8, edx=y_off:u16", check = 0xe3cc_1142, clobbers = "eax, edx, eflags")]
pub fn draw_offer_units(ctx: &mut Ctx, clan: u8, y_off: u16) {
    units_panel(ctx, clan, y_off, (OWN_UNITS_X, OWN_UNITS_Y), FIRST_SHOWN_OWN, 0);
}

/// Guest `0x464710`: the unit rows of the want side of `clan`: [`draw_offer_units`] with the
/// partner's frame, its first shown type and the picks on side 1.
#[port(0x464710, frame = 0x3c, abi = "eax=clan:u8, edx=y_off:u16", check = 0xe3cc_1142, clobbers = "eax, edx, eflags")]
pub fn draw_want_units(ctx: &mut Ctx, clan: u8, y_off: u16) {
    units_panel(ctx, clan, y_off, (PARTNER_UNITS_X, PARTNER_UNITS_Y), FIRST_SHOWN_PARTNER, 1);
}

/// Prints `value` in a small text box at (`x`, `y`) (the flash of the picked item), with the
/// guest row's stack as the text box sees it: the row's frame (3 saved registers, 0x3c bytes of
/// locals), the two pushed words (0xff, 0) below it with the return address `ret` of the call
/// site, and the digits at `buf_at` above the pushed words (0x14 for a unit, 8 for a stock kind).
fn pick_number(ctx: &mut Ctx, value: u16, x: u16, y: u16, buf_at: u32, ret: u32) {
    ctx.with_stack(0x48 + 8, |ctx, at| {
        ctx.wr32(at, 0xff);
        ctx.wr32(at + 4, 0);
        let s = crate::crt::string::itoa(ctx, value as u32, at + buf_at, 10);
        // The text box takes the pushed words as its stack arguments: its caller reserves its
        // return address too.
        ctx.with_stack(4, |ctx, ra| {
            ctx.wr32(ra, ret);
            text::draw_text_box(ctx, x, y, s, 1);
        });
    });
}

/// After the number of the pick record was shown: counts its frames and clears the record when
/// more than 0x1e have passed.
fn pick_record_tick(ctx: &mut Ctx) {
    let n = PICK_ZERO.get(ctx).wrapping_add(1);
    PICK_ZERO.set(ctx, n);
    if n > 0x1e {
        PICK_FLAG_A.set(ctx, 0);
        PICK_KIND_B.set(ctx, 0);
        PICK_INDEX_B.set(ctx, 0);
        PICK_ZERO.set(ctx, 0);
        PICK_FLAG_B.set(ctx, 0);
    }
}

/// Whether the pick record shows the number of item `index` of `kind` on `pick_side`.
fn record_shows(ctx: &Ctx, kind: u8, index: u8, clan: u32, pick_side: u8) -> bool {
    PICK_FLAG_A.get(ctx) != 0
        && PICK_FLAG_B.get(ctx) == 0
        && PICK_KIND_B.get(ctx) == kind
        && PICK_INDEX_B.get(ctx) == index
        && SIDE.get(ctx, clan) == pick_side
}

/// The hover test of an item box at column `col` (30 pixels wide) of the row `y_off` below the
/// rectangle: the pointer is inside it.
fn in_box(ctx: &Ctx, col: u16, y_off: u16) -> bool {
    let left = RECT_X.get(ctx) as i32 + col as i32 * 0x1e;
    let top = RECT_Y.get(ctx) as i32 + y_off as i32;
    let (mx, my) = pointer(ctx);
    mx > left + 0x28 && my > top && mx < left + 0x4d && my < top + 0x18
}

/// What differs between the two item rows ([`draw_offer_row`], [`draw_want_row`]).
struct Row {
    /// The side of the pick the row answers to (0 offer, 1 want).
    side: u8,
    /// Whether the unit sprites are drawn through the colour table (the offer side).
    remapped: bool,
    /// The list the hover count reads (counts of units on the side).
    hover_units: u32,
    /// The return addresses of the row's two text box calls (unit and stock number).
    ret_units: u32,
    ret_stock: u32,
}

/// The small item row of the pick of `clan` (units from `units`, 26 words, then stock from
/// `stock`, 3 words), `y_off` below the rectangle, half-size sprites in boxes 30 pixels apart
/// from 0x28: marks and flashes the picked item, hover counts, then fills the unused boxes of
/// six.
fn item_row(ctx: &mut Ctx, clan: u8, y_off: u16, units_at: u32, stock_at: u32, row: &Row) {
    let c = clan as u32;
    let mut col: u16 = 0;
    let mut k: u8 = 0;
    while k < 0x1a {
        let count = ctx.rd16(units_at + k as u32 * 2);
        if count != 0 {
            let x = RECT_X.get(ctx).wrapping_add(0x28).wrapping_add(col.wrapping_mul(0x1e));
            let y = RECT_Y.get(ctx).wrapping_add(y_off);
            let index = if k == 0x19 { 0x29e1 } else { (k as u16).wrapping_add(0x29cf) };
            if row.remapped {
                sprites::draw_half_remapped(ctx, x, y, index);
            } else {
                sprites::draw_half_plain(ctx, x, y, index);
            }
            if PICK_KIND.get(ctx) == 1 && k == PICK_INDEX.get(ctx) && SIDE.get(ctx, c) == row.side {
                PICK_KIND.set(ctx, 0xff);
                PICK_INDEX.set(ctx, 0xff);
            }
            if record_shows(ctx, 1, k, c, row.side) {
                let v = ctx.rd16(units_at + k as u32 * 2);
                let ty = RECT_Y.get(ctx).wrapping_add(y_off);
                pick_number(ctx, v, x, ty, 0x14, row.ret_units);
                pick_record_tick(ctx);
            }
            if in_box(ctx, col, y_off) {
                let key = units::records::stats_field_addr(ctx, k);
                let have = ctx.rd16(row.hover_units + c * 0x34 + k as u32 * 2);
                misc::count_step(ctx, key, 0, have);
            }
            col = col.wrapping_add(1);
        }
        k += 1;
    }
    let mut s: u8 = 0;
    while s < 3 {
        let count = ctx.rd16(stock_at + s as u32 * 2);
        if count != 0 {
            let index = (s as u16).wrapping_add(0x29f0);
            let x = RECT_X.get(ctx).wrapping_add(0x28).wrapping_add(col.wrapping_mul(0x1e));
            let y = RECT_Y.get(ctx).wrapping_add(y_off);
            sprites::draw_half_plain(ctx, x, y, index);
            if PICK_KIND.get(ctx) == 2 && PICK_INDEX.get(ctx) == s && SIDE.get(ctx, c) == row.side {
                sprites::draw_half_remapped(ctx, x, y, index);
                PICK_KIND.set(ctx, 0xff);
                PICK_INDEX.set(ctx, 0xff);
            }
            if record_shows(ctx, 2, s, c, row.side) {
                let v = ctx.rd16(stock_at + s as u32 * 2);
                let ty = RECT_Y.get(ctx).wrapping_add(y_off);
                pick_number(ctx, v, x, ty, 8, row.ret_stock);
                pick_record_tick(ctx);
            }
            if in_box(ctx, col, y_off) {
                let have = ctx.rd16(stock_at + s as u32 * 2);
                let key = util::dword_table_get(ctx, (s as u16).wrapping_add(0x28));
                misc::count_step(ctx, key, 0, have);
            }
            col = col.wrapping_add(1);
        }
        s += 1;
    }
    while col < 6 {
        let rx = RECT_X.get(ctx);
        let y0 = RECT_Y.get(ctx).wrapping_add(y_off);
        let x0 = rx.wrapping_add(col.wrapping_mul(0x1e)).wrapping_add(0x28);
        sprites::fill_span_bytes(ctx, x0, y0, x0.wrapping_add(0x1b), y0.wrapping_add(0x17), 0x2a, 0);
        col = col.wrapping_add(1);
    }
}

/// Guest `0x463abb`: the item row of the offer side of `clan` (`units_at` and `stock_at` the rows
/// of unit counts and stock amounts, `y_off` below the rectangle). The unit sprites go through
/// the colour table. The stack argument is not read.
#[port(
    0x463abb,
    frame = 0x48,
    abi = "eax=clan:u8, edx=y_off:u16, ebx=units_at:u32, ecx=stock_at:u32",
    pop = 4,
    check = 0x6d02_59f6,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_offer_row(ctx: &mut Ctx, clan: u8, y_off: u16, units_at: u32, stock_at: u32) {
    let row = Row { side: 0, remapped: true, hover_units: OFFER_UNITS, ret_units: 0x463be1, ret_stock: 0x463e64 };
    item_row(ctx, clan, y_off, units_at, stock_at, &row);
}

/// Guest `0x463f96`: the item row of the want side: as [`draw_offer_row`] on side 1, with plain
/// unit sprites and the hover counts of the want list.
#[port(
    0x463f96,
    frame = 0x48,
    abi = "eax=clan:u8, edx=y_off:u16, ebx=units_at:u32, ecx=stock_at:u32",
    pop = 4,
    check = 0x6d02_59f6,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn draw_want_row(ctx: &mut Ctx, clan: u8, y_off: u16, units_at: u32, stock_at: u32) {
    let row = Row { side: 1, remapped: false, hover_units: WANT_UNITS, ret_units: 0x4640c4, ret_stock: 0x46434f };
    item_row(ctx, clan, y_off, units_at, stock_at, &row);
}

/// The clan the screen of `clan` trades with: itself when its self-only flag is 1.
fn partner_of(ctx: &Ctx, clan: u8) -> u8 {
    if SELF_ONLY.get(ctx, clan as u32) == 1 { clan } else { PARTNER.get(ctx, clan as u32) }
}

/// Guest `0x46590f`: the portrait of the partner of `clan`: a shade box and the portrait sprite
/// (by the clan's [`WORD_4E2940`]) at a spot that follows the view offset byte, clipped; also
/// sets the first view limit word to 0x320.
#[port(0x46590f, frame = 0x10, abi = "eax=clan:u8", check = 0x4d9f_0750, clobbers = "eax, eflags")]
pub fn draw_partner_portrait(ctx: &mut Ctx, clan: u8) {
    let p = partner_of(ctx, clan);
    VIEW_LIMIT_0.set(ctx, 0x320);
    let shift = |ctx: &Ctx| (VIEW_OFFSET_BYTE.get(ctx) as i8 as i16 as u16) << 5;
    let s = shift(ctx);
    runs::shade_a(ctx, 0x2f8u16.wrapping_sub(s), 0x1c2u16.wrapping_sub(s), 0x1e6c, 1);
    let index = ctx.rd16(WORD_4E2940.at(p as u32)).wrapping_add(0x1e4b);
    let s = shift(ctx);
    sprites::draw_clipped(ctx, 0x2f8u16.wrapping_sub(s), 0x1c2u16.wrapping_sub(s), index, 1);
}

/// Guest `0x465a34`: a flag, tinted by the clan, for each other clan that the partner of `clan`
/// counts as an ally, in a row of 0x16 pixels a flag from the rectangle's (0x96, 0x96).
#[port(0x465a34, frame = 0x20, abi = "eax=clan:u8", check = 0x0462_6e5f, clobbers = "eax, eflags")]
pub fn draw_ally_flags(ctx: &mut Ctx, clan: u8) {
    let mut col: u8 = 0;
    for k in 0..4u8 {
        let p = PARTNER.get(ctx, clan as u32);
        if k == p || !diplomacy::allied(ctx, p, k) {
            continue;
        }
        let y = RECT_Y.get(ctx).wrapping_add(0x96);
        let x = RECT_X.get(ctx).wrapping_add(0x96).wrapping_add((col as u16) * 0x16);
        sprites::draw_clipped(ctx, x, y, 0x2b13, 0);
        let frame = (LOOP_FLAGS.get(ctx) & 7) as u16;
        runs::draw_tinted(ctx, x, y, frame.wrapping_add(0x2b13), 0, k);
        col = col.wrapping_add(1);
    }
}

/// Registers the ten zones of [`PANEL_ZONES`] as hit slots, each by its slot index, shifted by
/// the rectangle.
pub(super) fn register_zone_slots(ctx: &mut Ctx) {
    for i in 0..10u32 {
        let z = PANEL_ZONES + i * 0x18;
        let index = ctx.rd16(z);
        let (rx, ry) = (RECT_X.get(ctx), RECT_Y.get(ctx));
        let a = rx.wrapping_add(ctx.rd16(z + 4));
        let b = ry.wrapping_add(ctx.rd16(z + 8));
        let c = a.wrapping_add(ctx.rd16(z + 0xc));
        let d = b.wrapping_add(ctx.rd16(z + 0x10));
        util::set_slot(ctx, index, a, b, c, d);
    }
}

/// Guest `0x464f44`: registers the ten hit zones of the screen (slots 0 to 9 of
/// [`PANEL_ZONES`], each by its slot index, shifted by the rectangle), looks up which of the
/// slots 0xc to 0x14 the pointer is in and for the zones of the frames draws the highlight (the
/// zones 0xe, 0xf, 0x10 and 0x11 only when their enabled byte is set), then counts a hover step
/// for the zone's text and clears the slots 0xc to 0x15.
#[port(0x464f44, frame = 0x14, abi = "", check = 0x56fb_821b, clobbers = "eax, eflags")]
pub fn register_zones(ctx: &mut Ctx) {
    register_zone_slots(ctx);
    let at = util::slot_at_scroll(ctx, 0);
    // (frame x, frame y, enabled byte or 0, sprite, text index)
    let frame = |ctx: &mut Ctx, fx: u32, fy: u32, enabled: Option<u32>, sprite: u16| -> bool {
        if let Some(e) = enabled
            && ctx.rd8(e) == 0
        {
            return false;
        }
        let x = RECT_X.get(ctx).wrapping_add(ctx.rd16(fx));
        let y = RECT_Y.get(ctx).wrapping_add(ctx.rd16(fy));
        sprites::draw_clipped(ctx, x, y, sprite, 0);
        true
    };
    let text_index = match (at as u16).wrapping_sub(0xc) {
        0 | 7 => Some(0x70),
        1 | 8 => Some(0x71),
        2 => {
            frame(ctx, 0x496ec4, 0x496ec8, None, 0x2afd);
            Some(0x6c)
        }
        3 => frame(ctx, 0x496edc, 0x496ee0, Some(0x496ed4), 0x2afb).then_some(0x6a),
        4 => frame(ctx, 0x496ef4, 0x496ef8, Some(0x496eec), 0x2afc).then_some(0x6b),
        5 => frame(ctx, 0x496f0c, 0x496f10, Some(0x496f04), 0x2afb).then_some(0x6a),
        6 => frame(ctx, 0x496f24, 0x496f28, Some(0x496f1c), 0x2afc).then_some(0x6b),
        _ => None,
    };
    if let Some(i) = text_index {
        let key = util::dword_table_get(ctx, i);
        misc::count_step(ctx, key, 0, 0xffff);
    }
    for slot in 0xc..0x16u16 {
        util::set_slot(ctx, slot, 0, 0, 0, 0);
    }
}

/// Guest `0x4668aa`: the clicks on the stock boxes of clan `clan`'s row (`y_off` below the
/// rectangle, 0x3d pixels a box from the left, 0x6 apart): a click on a shown kind that
/// [`crate::trade::can_add`] allows (mode 2) calls set_record 0x1a and ends the loop; then a click
/// in the stock bar below calls set_record 0x1b with the 30-pixel column.
#[port(0x4668aa, frame = 0x20, abi = "eax=clan:u8, edx=y_off:u16", check = 0x6659_fcac, clobbers = "eax, edx, eflags")]
pub fn click_stock(ctx: &mut Ctx, clan: u8, y_off: u16) {
    let c = clan as u32;
    let mut j: u16 = 0;
    let mut i: u16 = 0;
    while (i as u32) < 3 {
        let given = ctx.rd16(GIVEN_STOCK + c * 6 + i as u32 * 2);
        if side_shows(ctx, c, given) {
            let left = (j as i32 + 1) * 6 + j as i32 * 0x37 + RECT_X.get(ctx) as i32;
            let top = RECT_Y.get(ctx) as i32 + y_off as i32;
            let (mx, my) = pointer(ctx);
            let hit = mx > left + 0x21
                && top < my
                && mx < left + 0x59
                && top + 0x30 > my
                && crate::layout::trade::CLICK_FLAG.get(ctx) != 0;
            if hit && crate::trade::can_add(ctx, clan, i as u8, 2) {
                network::order(ctx, clan, network::PICK, 2, i);
                break;
            }
            j = j.wrapping_add(1);
        }
        i = i.wrapping_add(1);
    }
    let (rx, ry) = (RECT_X.get(ctx) as i32, RECT_Y.get(ctx) as i32);
    let (mx, my) = pointer(ctx);
    if mx > rx + 0x28 && my > ry + 0x6f && mx < rx + 0xdc && my < ry + 0x87 && CLICK_FLAG.get(ctx) != 0 {
        let q = ((mx - (rx + 0x28)) / 0x1e) as u16;
        network::order(ctx, clan, network::TAKE_OFFERED, q, 0);
    }
}

/// Guest `0x466a09`: [`click_stock`] for the stock the partner of `clan` gave: the stock boxes
/// of `clan`'s partner (the amounts of the partner's row of the given stock, shown by `clan`'s
/// side), for [`crate::trade::can_add`] of the partner (mode 2); set_record 0x1a on a click on a
/// box, then 0x1c (not 0x1b) for the stock bar, which lies lower (0xb3 to 0xcb below the
/// rectangle).
#[port(0x466a09, abi = "eax=clan:u8, edx=y_off:u16", check = 0x6659_fcac, clobbers = "eax, edx, eflags")]
pub fn click_partner_stock(ctx: &mut Ctx, clan: u8, y_off: u16) {
    let partner = PARTNER.get(ctx, clan as u32);
    let mut j: u16 = 0;
    let mut i: u16 = 0;
    while (i as u32) < 3 {
        let given = ctx.rd16(GIVEN_STOCK + partner as u32 * 6 + i as u32 * 2);
        if side_shows(ctx, clan as u32, given) {
            let left = (j as i32 + 1) * 6 + j as i32 * 0x37 + RECT_X.get(ctx) as i32;
            let top = RECT_Y.get(ctx) as i32 + y_off as i32;
            let (mx, my) = pointer(ctx);
            let hit = mx > left + 0x21 && top < my && mx < left + 0x59 && top + 0x30 > my && CLICK_FLAG.get(ctx) != 0;
            if hit && crate::trade::can_add(ctx, partner, i as u8, 2) {
                network::order(ctx, clan, network::PICK, 2, i);
                break;
            }
            j = j.wrapping_add(1);
        }
        i = i.wrapping_add(1);
    }
    let (rx, ry) = (RECT_X.get(ctx) as i32, RECT_Y.get(ctx) as i32);
    let (mx, my) = pointer(ctx);
    if mx > rx + 0x28 && my > ry + 0xb3 && mx < rx + 0xdc && my < ry + 0xcb && CLICK_FLAG.get(ctx) != 0 {
        let q = ((mx - (rx + 0x28)) / 0x1e) as u16;
        network::order(ctx, clan, network::TAKE_WANTED, q, 0);
    }
}

/// The number of the unit types shown in `clan`'s given flags row that are outside the types
/// 0x10 to 0x18 (the original counts them in a word).
fn countable_units(ctx: &mut Ctx, clan: u8) -> u16 {
    let mut n: u16 = 0;
    for t in 0..0x1au32 {
        if ctx.rd8(GIVEN_FLAGS + clan as u32 * 0x1a + t) != 0 && units::kinds::class_outside_10_18(ctx, t as u8) != 0 {
            n = n.wrapping_add(1);
        }
    }
    n
}

/// The flag of `clan`, `x` and [`STRIP_Y`] from the rectangle's corner.
fn strip_flag(ctx: &mut Ctx, clan: u8, x: u16) {
    let (x, y) = (RECT_X.get(ctx).wrapping_add(x), RECT_Y.get(ctx).wrapping_add(STRIP_Y));
    sprites::draw_clipped(ctx, x, y, FLAG_POLE, 0);
    let frame = (LOOP_FLAGS.get(ctx) & 7) as u16;
    runs::draw_tinted(ctx, x, y, frame.wrapping_add(FLAG_POLE), 0, clan);
}

/// The strip between the two halves of the screen, how far down it is, and what is on it.
const STRIP_Y: u16 = 0x96;
const FLAG_POLE: u16 = 0x2b13;
/// The sign "OK" of the button that agrees, which has its letters in the middle.
const OK_SIGN: u16 = 0x2b12;
/// The sign of the same button that offers.
const OFFER_SIGN: u16 = 0x2b11;
/// The top hat of a messenger who waits to be heard (32 pictures), as in [`super::panel::draw`].
const MESSENGER: u16 = 0x2efd;
/// Where the strip has the flag of the other player, that of this one, and the sign "OK" from its flag.
const OTHER_FLAG_X: u16 = 0x2c;
const OWN_FLAG_X: u16 = 0x60;
const OK_FROM_FLAG: (u16, u16) = (0xa, 0xfffa);

/// Fix C53, between two players: the flag of `clan` on the strip, with the sign "OK" once it has agreed.
fn strip_player(ctx: &mut Ctx, clan: u8, x: u16, agreed: bool) {
    strip_flag(ctx, clan, x);
    if agreed {
        let x = RECT_X.get(ctx).wrapping_add(x).wrapping_add(OK_FROM_FLAG.0);
        let y = RECT_Y.get(ctx).wrapping_add(STRIP_Y).wrapping_add(OK_FROM_FLAG.1);
        sprites::draw_clipped(ctx, x, y, OK_SIGN, 0);
    }
}

/// The bar of the price between the two faces: its left and right sides, its bottom and its height.
const BAR_X: (u16, u16) = (0xfd, 0x107);
const BAR_BOTTOM: u16 = 0xc8;
const BAR_HEIGHT: u16 = 0x54;
/// Its colours for a good, a middling and a bad price.
const GOOD: u8 = 0x30;
const MIDDLING: u8 = 0xb4;
const BAD: u8 = 0x91;

/// Fills the rows of the bar from `from` to `to`, both counted, above its bottom.
fn fill_bar(ctx: &mut Ctx, from: u16, to: u16, colour: u8) {
    let (rx, ry) = (RECT_X.get(ctx), RECT_Y.get(ctx));
    let bottom = ry.wrapping_add(BAR_BOTTOM);
    let (left, right) = (rx.wrapping_add(BAR_X.0), rx.wrapping_add(BAR_X.1));
    sprites::fill_span_bytes(ctx, left, bottom.wrapping_sub(to), right, bottom.wrapping_sub(from), colour, 0);
}

/// Fix C53, between two players: what `clan` wins or loses by the lists of `asker` ([`network::gain`]), from a mark in the
/// middle of the bar, which is an even deal, up to the smiling face or down to the other.
fn draw_gain(ctx: &mut Ctx, asker: u8, clan: u8) {
    const MIDDLE: u16 = BAR_HEIGHT / 2;
    let gain = network::gain(ctx, asker, clan, MIDDLE as i32 - 1);
    if gain > 0 {
        fill_bar(ctx, MIDDLE + 2, MIDDLE + 1 + gain as u16, GOOD);
    } else if gain < 0 {
        fill_bar(ctx, MIDDLE - 1 - gain.unsigned_abs() as u16, MIDDLE - 2, BAD);
    }
    fill_bar(ctx, MIDDLE - 1, MIDDLE + 1, MIDDLING);
}

/// Fix C53: the screen of a player who waits for the other to open his. Nothing is on offer yet: the messenger that the
/// other has not heard turns in both halves, and the button shows the time that is left.
fn draw_waiting(ctx: &mut Ctx, asker: u8) {
    let (rx, ry) = (RECT_X.get(ctx), RECT_Y.get(ctx));
    // The boxes of the items, three large ones in each half and six small, are empty as those with nothing in them.
    let mut empty = |x: u16, y: u16, w: u16, h: u16| {
        let (x, y) = (rx.wrapping_add(x), ry.wrapping_add(y));
        sprites::fill_span_bytes(ctx, x, y, x.wrapping_add(w), y.wrapping_add(h), 0x2a, 0);
    };
    for (large, small) in [(0x31, 0x6f), (0xda, 0xb3)] {
        (0..3).for_each(|i| empty(0x27 + i * 0x3d, large, 0x37, 0x2f));
        (0..6).for_each(|i| empty(0x28 + i * 0x1e, small, 0x1b, 0x17));
    }
    let hat = (TICK_COUNTER.get(ctx) as u16 & 0x1f).wrapping_add(MESSENGER);
    for y in [0x35, 0xde] {
        sprites::draw_clipped(ctx, rx.wrapping_add(0x71), ry.wrapping_add(y), hat, 0);
    }
    draw_clock(ctx, asker);
}

/// Draws `sign` on the button that agrees.
fn draw_button(ctx: &mut Ctx, sign: u16) {
    let x = ctx.rd16(MARKER_X).wrapping_add(RECT_X.get(ctx));
    let y = ctx.rd16(MARKER_Y).wrapping_add(RECT_Y.get(ctx));
    sprites::draw_clipped(ctx, x, y, sign, 0);
}

/// The button that agrees as a clock, by the count of the barter of `asker`.
fn draw_clock(ctx: &mut Ctx, asker: u8) {
    let index = ctx.rd16(WORD_4E2938.at(asker as u32)).wrapping_add(0x2b00);
    draw_button(ctx, index);
}

/// Guest `0x465b8c`: draws the barter screen of `clan` and registers its hit zones. First, the
/// scroll arrows of the unit panels are enabled (zone bytes 0x44, 0x5c for the clan's own
/// side, 0x74, 0x8c for the other) when the panel shows the unit rows (state 1) and more than
/// three unit types are on offer. Then the backdrop, the unit and stock panels of the screen's
/// clan (the clan itself or, unless it is self-only, its partner) and of its partner, the two
/// item rows, the partner portrait and ally flags, the open and ratio markers and the ratio bar
/// (up to 0x54 pixels, coloured by its length), and the zones ([`register_zones`]). Resets the
/// last pick to none.
#[port(0x465b8c, frame = 0x2c, abi = "eax=clan:u8", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn draw_screen(ctx: &mut Ctx, clan: u8) {
    let p = partner_of(ctx, clan);
    let state = |ctx: &Ctx, c: u8| ctx.rd16(PANEL_STATE.at(c as u32));
    let own = state(ctx, clan) == 1 && (countable_units(ctx, clan) as i32) > 3;
    let (a, b) =
        if clan == p { (PANEL_ZONES + 0x44, PANEL_ZONES + 0x5c) } else { (PANEL_ZONES + 0x74, PANEL_ZONES + 0x8c) };
    ctx.wr8(a, own as u8);
    ctx.wr8(b, own as u8);
    let other = PARTNER.get(ctx, clan as u32);
    let theirs = state(ctx, other) == 1 && (countable_units(ctx, other) as i32) > 3;
    let (a, b) =
        if clan != p { (PANEL_ZONES + 0x44, PANEL_ZONES + 0x5c) } else { (PANEL_ZONES + 0x74, PANEL_ZONES + 0x8c) };
    ctx.wr8(a, theirs as u8);
    ctx.wr8(b, theirs as u8);
    let (rx, ry) = (RECT_X.get(ctx), RECT_Y.get(ctx));
    sprites::draw_clipped(ctx, rx, ry, 0x2af8, 0);
    // Fix C53: between two players, whether each has agreed; none while one waits for the other.
    let waits = network::waiting(ctx, clan);
    let agreed = network::agreed(ctx, clan);
    if waits {
        draw_waiting(ctx, p);
        strip_flag(ctx, other, OTHER_FLAG_X);
        register_zones(ctx);
        return;
    }
    draw_offer_units(ctx, p, 0x31);
    draw_offer_stock(ctx, p, 0x31);
    let q = PARTNER.get(ctx, p as u32);
    if q != 0xff {
        draw_want_units(ctx, q, 0xda);
        draw_want_stock(ctx, q, 0xda);
    }
    let c = p as u32;
    // The rows see the guest's stack (their text boxes read it): this frame (6 saved registers,
    // 0x14 bytes of locals), the pushed side word and the return address of each call.
    ctx.with_stack(0x2c + 8, |ctx, at| {
        ctx.wr32(at, 0x465d74);
        ctx.wr32(at + 4, 0);
        draw_offer_row(ctx, p, 0x6f, OFFER_UNITS + c * 0x34, OFFER_STOCK + c * 6);
        ctx.wr32(at, 0x465d95);
        ctx.wr32(at + 4, 1);
        draw_want_row(ctx, p, 0xb3, WANT_UNITS + c * 0x34, WANT_STOCK + c * 6);
    });
    PICK_KIND.set(ctx, 0xff);
    PICK_INDEX.set(ctx, 0xff);
    draw_ally_flags(ctx, clan);
    let partner = PARTNER.get(ctx, clan as u32);
    if let Some((mine, theirs)) = agreed {
        strip_player(ctx, partner, OTHER_FLAG_X, theirs);
        strip_player(ctx, clan, OWN_FLAG_X, mine);
        // The button has a sign when there is something to offer or to agree to.
        if !network::nothing(ctx, p) {
            if !mine {
                draw_button(ctx, if theirs { OK_SIGN } else { OFFER_SIGN });
            }
            draw_gain(ctx, p, clan);
        }
        register_zones(ctx);
        return;
    }
    if partner != 0xff {
        strip_flag(ctx, partner, OTHER_FLAG_X);
    }
    let r = partner_of(ctx, p);
    if OPEN.get(ctx, r as u32) != 0 {
        draw_clock(ctx, r);
        if RATIO.get(ctx, p as u32) >= 100 {
            draw_button(ctx, OK_SIGN);
        }
    } else {
        draw_button(ctx, OFFER_SIGN);
    }
    if OPEN.get(ctx, p as u32) != 0 {
        let mut v = (RATIO.get(ctx, p as u32) as i32 * BAR_HEIGHT as i32) / 100;
        let mut colour = GOOD;
        if (v as u16) as i32 > BAR_HEIGHT as i32 {
            v = BAR_HEIGHT as i32;
        }
        if (v as u16) as i32 <= 0x41 {
            colour = MIDDLING;
        }
        if (v as u16) as i32 <= 0x1e {
            colour = BAD;
        }
        fill_bar(ctx, 0, v as u16, colour);
    }
    register_zones(ctx);
}
