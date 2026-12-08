//! The barter screen: handing the offers over to the slot buildings, picking an item to offer,
//! and the clicks on the item rows (P3-029).

use crate::ai;
use crate::buildings;
use crate::economy::{stock, storage};
use crate::groups;
use crate::layout::buildings::{Building, TYPE_8_LIMIT};
use crate::layout::map::{SCROLL_X, SCROLL_Y};
use crate::layout::players::CONTROLLER_HUMAN;
use crate::layout::trade::*;
use crate::layout::video::{RECT_X, RECT_Y};
use crate::misc::small;
use crate::players;
use crate::port::{Ctx, Mem, port};
use crate::trade::{can_add, unit_row};
use crate::units;

/// The stockpile entries, indexed `clan * 4 + kind`, eight bytes each: the theft floor word, then
/// the amount word.
const STOCKPILE: u32 = 0x4e2ea8;

/// Guest `0x461621`: for each unit type `i` that clan `b` offers (a count `n`, then `n` times):
/// finds the first slot building of clan `a` whose members not owned by the building's owner
/// number fewer than half of [`TYPE_8_LIMIT`] and, when `b` is human, takes the first member of
/// type `i` from `b`'s slot buildings and adds it to that building, lowering the offer by one.
/// Then the stock `b` offers is spent (when `b` is human) and added to the stockpile of `a`
/// (both words) and the offer cleared. The loop counters are bytes, as in the original.
#[port(0x461621, abi = "eax=a:u8, edx=b:u8", check = 0xe3cc_1142, clobbers = "eax, edx, eflags")]
pub fn take_offers(ctx: &mut Ctx, a: u8, b: u8) {
    ctx.with_stack(0x40, |ctx, out| take_offers_in(ctx, out, a, b));
}

fn take_offers_in(ctx: &mut Ctx, out: u32, a: u8, b: u8) {
    let (a32, b32) = (a as u32, b as u32);
    let mut i: u8 = 0;
    while (i as u32) < 0x1a {
        let n = ctx.rd16(OFFER_UNITS + b32 * 0x34 + i as u32 * 2);
        if n != 0 {
            let mut k: u8 = 0;
            while (k as u32) < n as u32 {
                let mut id = 0xffffu16;
                let mut j = 0u32;
                while j < 10 {
                    let at = SLOTS + a32 * 0x14 + j * 2;
                    let slot = ctx.rd16(at);
                    if slot != 0xffff {
                        let list = Building::at(slot as u32).addr.wrapping_add(0xc);
                        buildings::field_0c_addr(ctx, slot);
                        let len = groups::len_reg(ctx, list) as u16;
                        let mut count: u16 = 0;
                        for t in 0..len {
                            let unit = groups::value_at(ctx, list, t) as u16;
                            let owner = units::records::owner(ctx, unit);
                            if owner != buildings::owner(ctx, slot).0 as u8 {
                                count = count.wrapping_add(1);
                            }
                        }
                        if (count as i32) < (TYPE_8_LIMIT.get(ctx) as i32) / 2 {
                            id = ctx.rd16(at);
                            break;
                        }
                    }
                    j += 1;
                }
                if id != 0xffff && players::controller(ctx, b) == CONTROLLER_HUMAN {
                    let member = crate::trade::find_slot_member(ctx, b, i, out) as u16;
                    if member != 0xffff {
                        let building = ctx.rd16(out);
                        crate::trade::remove_from_slots(ctx, building, member);
                        let list = Building::at(id as u32).addr.wrapping_add(0xc);
                        groups::add(ctx, list, 1, member);
                        let at = OFFER_UNITS + b32 * 0x34 + i as u32 * 2;
                        let v = ctx.rd16(at).wrapping_sub(1);
                        ctx.wr16(at, v);
                    }
                }
                k = k.wrapping_add(1);
            }
        }
        i += 1;
    }
    for m in 0..3u32 {
        let at = OFFER_STOCK + b32 * 6 + m * 2;
        if ctx.rd16(at) == 0 {
            continue;
        }
        if players::controller(ctx, b) == CONTROLLER_HUMAN {
            let amount = ctx.rd16(at);
            storage::spend(ctx, m as u8, amount, b);
        }
        let add = ctx.rd16(at);
        let entry = STOCKPILE + (a32 * 4 + m) * 8;
        let amount = ctx.rd16(entry + 2).wrapping_add(add);
        let floor = ctx.rd16(entry).wrapping_add(add);
        ctx.wr16(entry + 2, amount);
        ctx.wr16(at, 0);
        ctx.wr16(entry, floor);
    }
}

/// Guest `0x46249d`: adds one of item `item` to the pick of clan `a`, for `mode` 1 (a unit type)
/// or 2 (a stock kind); any other mode does nothing. The pick record and the pick globals are
/// set, and the count on the clan's side ([`SIDE`]: offer or want) goes up by one. A unit is
/// added only while the side holds fewer than 8 units in all (a byte sum). A stock kind is
/// added without a check when the clan (or its partner, on the want side) is human, else only
/// while a fifth of what the stock holds exceeds the amount already on the side.
#[port(
    0x46249d,
    frame = 0x34,
    abi = "eax=a:u8, edx=mode:u8, ebx=item:u8",
    check = 0xec9e_e608,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn pick_add(ctx: &mut Ctx, a: u8, mode: u8, item: u8) {
    let (a32, i32_) = (a as u32, item as u32);
    let side = SIDE.get(ctx, a32);
    match mode {
        1 => {
            let list = if side == 0 { OFFER_UNITS } else { WANT_UNITS };
            let mut sum: u8 = 0;
            for t in 0..0x1au32 {
                let at = list + a32 * 0x34 + t * 2;
                if ctx.rd16(at) != 0 {
                    sum = sum.wrapping_add(ctx.rd8(at));
                }
            }
            if sum >= 8 {
                return;
            }
            set_pick(ctx, side, item, 1);
            let at = list + a32 * 0x34 + i32_ * 2;
            let v = ctx.rd16(at).wrapping_add(1);
            ctx.wr16(at, v);
        }
        2 => {
            set_pick(ctx, side, item, 2);
            let (list, who) = if side == 0 { (OFFER_STOCK, a) } else { (WANT_STOCK, PARTNER.get(ctx, a32)) };
            let at = list + a32 * 6 + i32_ * 2;
            if players::controller(ctx, who) == CONTROLLER_HUMAN {
                let v = ctx.rd16(at).wrapping_add(1);
                ctx.wr16(at, v);
                return;
            }
            let have = ctx.rd16(at);
            let v = ctx.with_stack(0x20, |ctx, s| {
                // The out words of the amounts: food, stone, metal scraps, zero.
                for k in 0..8 {
                    ctx.wr32(s + k * 4, 0);
                }
                let (food, stone, metal, zero) = (s + 0x10, s + 0xc, s + 4, s + 0x14);
                stock::amounts_into(ctx, food, stone, metal, zero, who);
                match item {
                    0 => ctx.rd32(metal),
                    1 => ctx.rd32(food),
                    2 => ctx.rd32(stone),
                    _ => 0xffff,
                }
            });
            if (v as u16 as i32) / 5 > have as i32 {
                let v = ctx.rd16(at).wrapping_add(1);
                ctx.wr16(at, v);
            }
        }
        _ => {}
    }
}

/// Records a pick of `item` on `side`: the pick record (flags, side, kind, zero, index) and the
/// last-pick globals.
fn set_pick(ctx: &mut Ctx, side: u8, item: u8, kind: u8) {
    PICK_SIDE_B.set(ctx, side);
    PICK_INDEX_B.set(ctx, item);
    PICK_ZERO.set(ctx, 0);
    PICK_FLAG_B.set(ctx, 0);
    PICK_INDEX.set(ctx, item);
    PICK_SIDE.set(ctx, side);
    PICK_FLAG_A.set(ctx, 1);
    PICK_KIND_B.set(ctx, kind);
    PICK_KIND.set(ctx, kind);
}

/// Guest `0x462f88`: rebuilds the "given" lists of clan `a`: all cleared, then every unit type
/// but 25 that is outside classes 0x10 to 0x18 and has the pair flag with `a` gets a flag and a
/// count of 1. Then the given stock words are set: all 1 when [`SELF_ONLY`] is 0 or `a` is
/// human, else each is 1 when the clan's own figure (`ai::quad_into`) does not exceed its stock.
#[port(0x462f88, frame = 0x8c, abi = "eax=a:u8", check = 0x7063_1863, clobbers = "eax, eflags")]
pub fn reset_given(ctx: &mut Ctx, a: u8) {
    let a32 = a as u32;
    for i in 0..0x1au32 {
        ctx.wr8(GIVEN_FLAGS + a32 * 0x1a + i, 0);
        ctx.wr16(GIVEN_UNITS + unit_row(a) + i * 2, 0);
    }
    for i in 0..0x1au8 {
        if units::kinds::class_outside_10_18(ctx, i) != 0 && units::records::kind_pair_flag(ctx, a, i) != 0 && i != 0x19
        {
            let at = GIVEN_UNITS + unit_row(a) + i as u32 * 2;
            let v = ctx.rd16(at).wrapping_add(1);
            ctx.wr8(GIVEN_FLAGS + a32 * 0x1a + i as u32, 1);
            ctx.wr16(at, v);
        }
    }
    if SELF_ONLY.get(ctx, a32) == 0 || players::controller(ctx, a) == CONTROLLER_HUMAN {
        for k in 0..3 {
            ctx.wr16(GIVEN_STOCK + a32 * 6 + k * 2, 1);
        }
        return;
    }
    // The frame of the original: the quad outputs and the amounts at fixed offsets from `e`.
    ctx.with_stack(0x80, |ctx, e| {
        // (quad out a, b, c; amounts food, stone, metal, zero; the quad value read)
        let blocks: [([u32; 3], [u32; 4], u32, u32); 3] = [
            ([0x10, 0x14, 0xc], [0x58, 0x4c, 0x44, 0x5c], 0, 0xc),
            ([0x1c, 0x20, 0x18], [0x60, 0x3c, 0x64, 0x40], 1, 0x1c),
            ([4, 8, 0], [0x48, 0x50, 0x54, 0x68], 2, 8),
        ];
        for (n, (q, m, kind, read)) in blocks.into_iter().enumerate() {
            ai::quad_into(ctx, a32, e + q[0], e + q[1], e + q[2]);
            for off in m {
                ctx.wr32(e + off, 0);
            }
            stock::amounts_into(ctx, e + m[0], e + m[1], e + m[2], e + m[3], a);
            let amount = match kind {
                0 => ctx.rd32(e + m[2]),
                1 => ctx.rd32(e + m[0]),
                _ => ctx.rd32(e + m[1]),
            } & 0xffff;
            let diff = (ctx.rd32(e + read) as i32).wrapping_sub(amount as i32);
            ctx.wr16(GIVEN_STOCK + a32 * 6 + n as u32 * 2, (diff <= 0) as u16);
        }
    });
}

/// Whether the click flag is set (read last, only when the pointer is inside a box).
fn down(ctx: &Ctx) -> bool {
    CLICK_FLAG.get(ctx) != 0
}

/// The click tests on the item rows of the barter screen of clan `a` (`owner` = clan whose given
/// flags are shown, `first` = the global holding the first item shown, `y_add` the row offset).
/// Shared by [`click_own`] and [`click_partner`]; they differ in the geometry of the stock click.
fn click_items(ctx: &mut Ctx, a: u8, owner: u8, y_add: u8, first: impl Fn(&mut Ctx) -> u16) {
    let mut j: u16 = 0;
    let mut seen: u32 = 0;
    let mut i: u16 = 0;
    while (i as u32) < 0x1a {
        let flag = ctx.rd8(GIVEN_FLAGS + owner as u32 * 0x1a + i as u32);
        if flag != 0 && units::kinds::class_outside_10_18(ctx, i as u8) != 0 {
            // The guest reads the first-shown word only when a given item is found.
            if seen as u16 != first(ctx) {
                seen += 1;
            } else {
                // The guest reads the rectangle, pointer and click flag only as far as each test
                // gets (rect_x, scroll_x; then rect_y, scroll_y; then the click flag).
                let left = j as i32 * 0x38 + (j as i32 + 1) * 6 + RECT_X.get(ctx) as i32;
                let mx = SCROLL_X.get(ctx) as i32;
                let hit = left + 0x21 < mx && {
                    let top = RECT_Y.get(ctx) as i32 + y_add as i32;
                    let my = SCROLL_Y.get(ctx) as i32;
                    top < my && mx < left + 0x59 && top + 0x30 > my
                };
                if hit && down(ctx) && can_add(ctx, owner, i as u8, 1) {
                    small::set_record(ctx, a, 0x1a, 1, i, 0, 0);
                }
                j += 1;
            }
            if j > 2 {
                break;
            }
        }
        i += 1;
    }
}

/// Guest `0x46348e`: the clicks on the row of clan `a`'s own given items (rows start `y_add`
/// below the rectangle) and on its stock row: a click on item `i` (30 pixels wide, after the
/// third box) that [`can_add`] allows calls set_record 0x1a, one on the stock row calls 0x1b.
#[port(0x46348e, frame = 0x34, abi = "eax=a:u8, edx=y_add:u8", check = 0x6659_fcac, clobbers = "eax, edx, eflags")]
pub fn click_own(ctx: &mut Ctx, a: u8, y_add: u8) {
    click_items(ctx, a, a, y_add, |c| FIRST_SHOWN_OWN.get(c));
    let rx = RECT_X.get(ctx) as i32;
    let mx = SCROLL_X.get(ctx) as i32;
    if mx > rx + 0x28
        && {
            let ry = RECT_Y.get(ctx) as i32;
            let my = SCROLL_Y.get(ctx) as i32;
            my > ry + 0x6f && mx < rx + 0xdc && my < ry + 0x87
        }
        && down(ctx)
    {
        let q = ((mx - (rx + 0x28)) / 0x1e) as u16;
        small::set_record(ctx, a, 0x1b, q, 0, 0, 0);
    }
}

/// Guest `0x46361d`: like [`click_own`] for the partner's given items (the flags of the partner of
/// `a`), with the stock row lower and records 0x1a and 0x1c.
#[port(0x46361d, abi = "eax=a:u8, edx=y_add:u8", check = 0x6659_fcac, clobbers = "eax, edx, eflags")]
pub fn click_partner(ctx: &mut Ctx, a: u8, y_add: u8) {
    let partner = PARTNER.get(ctx, a as u32);
    click_items(ctx, a, partner, y_add, |c| FIRST_SHOWN_PARTNER.get(c));
    let rx = RECT_X.get(ctx) as i32;
    let mx = SCROLL_X.get(ctx) as i32;
    if mx > rx + 0x28
        && {
            let ry = RECT_Y.get(ctx) as i32;
            let my = SCROLL_Y.get(ctx) as i32;
            my > ry + 0xb3 && mx < rx + 0xdc && my < ry + 0xcb
        }
        && down(ctx)
    {
        let q = ((mx - (rx + 0x31)) / 0x1e) as u16;
        small::set_record(ctx, a, 0x1c, q, 0, 0, 0);
    }
}
