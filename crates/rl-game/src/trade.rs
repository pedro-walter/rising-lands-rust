//! Barter between clans: each clan has an offer and a want list of units and stock, a partner
//! and a pick record ([`crate::layout::trade`]), and the per-clan lists of ten word slots.
//! Roles are inferred from the ports of P3-006.

use crate::buildings;
use crate::diplomacy;
use crate::economy::storage;
use crate::groups::{self, List};
use crate::layout::buildings::Building;
use crate::layout::economy::stock as stock_entry;
use crate::layout::players::{CONTROLLER_AI, CONTROLLER_HUMAN};
use crate::layout::trade::*;
use crate::players;
use crate::port::{Ctx, Mem, port};
use crate::savefile;
use crate::units;

mod delivery;
mod exchange;
pub(crate) mod flow;
pub(crate) mod network;
pub(crate) mod panel;
mod screen;
pub(crate) mod swap;
mod wants;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod exchange_tests;

#[cfg(test)]
mod screen_tests;

#[cfg(test)]
mod barter_world;

#[cfg(test)]
mod flow_tests;

#[cfg(test)]
mod members_tests;

#[cfg(test)]
mod network_tests;

#[cfg(test)]
mod panel_tests;

#[cfg(test)]
mod swap_tests;

/// The byte offset of `clan`'s row of unit counts in a unit list.
pub(crate) fn unit_row(clan: u8) -> u32 {
    clan as u32 * UNIT_ROW
}

/// The byte offset of `clan`'s row in a stock list.
fn stock_row(clan: u8) -> u32 {
    clan as u32 * STOCK_ROW
}

/// Resets the barter slot of `clan`: no partner, the open flag set, the other flags and the
/// ratio words cleared.
fn reset_slot(ctx: &mut Ctx, clan: u32) {
    FLAG_4E2E7C.set(ctx, clan, 0);
    OPEN.set(ctx, clan, 1);
    SELF_ONLY.set(ctx, clan, 0);
    PARTNER.set(ctx, clan, 0xff);
    RATIO.set(ctx, clan, 0);
    WORD_4E2940.set(ctx, clan, 0);
    WORD_4E2938.set(ctx, clan, 0);
}

/// Guest `0x46027c`: resets the barter slots of the four clans.
#[port(0x46027c, abi = "", check = 0xb729_89a7, clobbers = "eax, eflags")]
pub fn reset_all(ctx: &mut Ctx) {
    for clan in 0..4 {
        reset_slot(ctx, clan);
    }
}

/// Guest `0x46634e`: resets the barter slots of clans `a` and `b`.
#[port(0x46634e, abi = "eax=a:u8, edx=b:u8", check = 0x6169_c0d2, clobbers = "eax, edx, eflags")]
pub fn reset_pair(ctx: &mut Ctx, a: u8, b: u8) {
    reset_slot(ctx, a as u32);
    reset_slot(ctx, b as u32);
}

/// Guest `0x461ee0`: clears the partner of the four clans (0xff).
#[port(0x461ee0, abi = "", check = 0xd601_5f6b, clobbers = "eax, eflags")]
pub fn clear_partners(ctx: &mut Ctx) {
    for clan in 0..4 {
        PARTNER.set(ctx, clan, 0xff);
    }
}

/// Guest `0x4622a9`: sets the side of `clan` ([`SIDE`]).
#[port(0x4622a9, abi = "eax=clan:u8, edx=side:u8", check = 0x8103_8145, clobbers = "eax, eflags")]
pub fn set_side(ctx: &mut Ctx, clan: u8, side: u8) {
    SIDE.set(ctx, clan as u32, side);
}

/// Guest `0x465818`: `clan` itself when its [`SELF_ONLY`] flag is 1, else its [`PARTNER`].
#[port(0x465818, abi = "eax=clan:u8 -> eax", check = 0x7b22_b7d7, clobbers = "eflags")]
pub fn partner_or_self(ctx: &mut Ctx, clan: u8) -> u8 {
    if SELF_ONLY.get(ctx, clan as u32) == 1 { clan } else { PARTNER.get(ctx, clan as u32) }
}

/// How many entries of the `n` words at `at` are non-zero (as a byte).
fn nonzero(ctx: &Ctx, at: u32, n: u32) -> u8 {
    (0..n).filter(|i| ctx.rd16(at + i * 2) != 0).count() as u8
}

/// Guest `0x462870`, with the register it returns: whether `item` may be added to the offer of
/// the clan in the low byte of `eax` under `mode` (AL; the other bits of EAX are kept when the
/// answer comes from a list entry). Mode 1: the unit list [`GIVEN_UNITS`] holds `item`; mode 2:
/// the stock list of the clan's side holds it; either, or any other mode: fewer than
/// [`MAX_ITEMS`] distinct items on the clan's side. Rust callers use [`can_add`].
#[port(
    0x462870,
    abi = "eax=eax:u32, edx=item:u8, ebx=mode:u8 -> eax",
    check = 0x794f_707d,
    clobbers = "edx, ebx, eflags"
)]
pub fn can_add_reg(ctx: &mut Ctx, eax: u32, item: u8, mode: u8) -> u32 {
    let clan = eax as u8;
    let yes = (eax & !0xff) | 1;
    match mode {
        1 if ctx.rd16(GIVEN_UNITS + unit_row(clan) + item as u32 * 2) != 0 => return yes,
        2 => {
            let list = if SIDE.get(ctx, clan as u32) == 0 { OFFER_STOCK } else { WANT_STOCK };
            if ctx.rd16(list + stock_row(clan) + item as u32 * 2) != 0 {
                return yes;
            }
        }
        _ => {}
    }
    let (units, stocks) =
        if SIDE.get(ctx, clan as u32) == 0 { (OFFER_UNITS, OFFER_STOCK) } else { (WANT_UNITS, WANT_STOCK) };
    let items = nonzero(ctx, units + unit_row(clan), UNIT_TYPES).wrapping_add(nonzero(
        ctx,
        stocks + stock_row(clan),
        STOCK_KINDS,
    ));
    (items < MAX_ITEMS) as u32
}

/// Whether `item` may be added to the offer of `clan` under `mode` ([`can_add_reg`]).
pub fn can_add(ctx: &mut Ctx, clan: u8, item: u8, mode: u8) -> bool {
    can_add_reg(ctx, clan as u32, item, mode) & 0xff != 0
}

/// Finds the `n`-th non-empty entry of the clan's unit list at `units`, then of its stock list at
/// `stocks`, counting on from the units (the counter wraps at 8 bits). `Some((kind, index, at))`
/// with kind 1 for a unit, 2 for a stock kind and `at` the address of the word.
fn nth_entry(ctx: &Ctx, clan: u8, n: u8, units: u32, stocks: u32) -> Option<(u8, u8, u32)> {
    let mut seen = 0u8;
    for i in 0..UNIT_TYPES {
        let at = units + unit_row(clan) + i * 2;
        if ctx.rd16(at) == 0 {
            continue;
        }
        if n == seen {
            return Some((1, i as u8, at));
        }
        seen = seen.wrapping_add(1);
    }
    for i in 0..STOCK_KINDS {
        let at = stocks + stock_row(clan) + i * 2;
        if ctx.rd16(at) == 0 {
            continue;
        }
        if n == seen {
            return Some((2, i as u8, at));
        }
        seen = seen.wrapping_add(1);
    }
    None
}

/// Guest `0x462c65`: takes one off the `n`-th entry of the offer of `clan` (units first, then
/// stock; nothing when there are fewer entries), counts it in the matching "given" list and fills
/// the pick records.
#[port(0x462c65, abi = "eax=clan:u8, edx=n:u8", check = 0x1cb0_da12, clobbers = "eax, edx, eflags")]
pub fn take_offered(ctx: &mut Ctx, clan: u8, n: u8) {
    let Some((kind, index, at)) = nth_entry(ctx, clan, n, OFFER_UNITS, OFFER_STOCK) else { return };
    let side = SIDE.get(ctx, clan as u32);
    let count = ctx.rd16(at);
    if kind == 1 {
        let given_at = GIVEN_UNITS + (at - OFFER_UNITS);
        PICK_INDEX.set(ctx, index);
        PICK_KIND.set(ctx, 1);
        PICK_FLAG_A.set(ctx, 1);
        PICK_KIND_B.set(ctx, 1);
        PICK_SIDE.set(ctx, side);
        PICK_FLAG_B.set(ctx, 1);
        PICK_SIDE_B.set(ctx, side);
        PICK_INDEX_B.set(ctx, index);
        let given = ctx.rd16(given_at).wrapping_add(1);
        PICK_ZERO.set(ctx, 0);
        ctx.wr16(at, count.wrapping_sub(1));
        ctx.wr16(given_at, given);
    } else {
        let given_at = GIVEN_STOCK + (at - OFFER_STOCK);
        PICK_INDEX.set(ctx, index);
        let given = ctx.rd16(given_at).wrapping_add(1);
        PICK_KIND.set(ctx, 2);
        PICK_SIDE.set(ctx, side);
        PICK_SIDE_B.set(ctx, side);
        PICK_INDEX_B.set(ctx, index);
        ctx.wr16(at, count.wrapping_sub(1));
        PICK_FLAG_A.set(ctx, 1);
        PICK_KIND_B.set(ctx, 2);
        PICK_FLAG_B.set(ctx, 1);
        PICK_ZERO.set(ctx, 0);
        ctx.wr16(given_at, given);
    }
}

/// Guest `0x462d89`: takes one off the `n`-th entry of the want list of `clan` and fills the pick
/// record; a unit sets only the first three bytes, a stock entry the rest as well.
#[port(0x462d89, abi = "eax=clan:u8, edx=n:u8", check = 0x3aa6_b9eb, clobbers = "eax, edx, eflags")]
pub fn take_wanted(ctx: &mut Ctx, clan: u8, n: u8) {
    let Some((kind, index, at)) = nth_entry(ctx, clan, n, WANT_UNITS, WANT_STOCK) else { return };
    let side = SIDE.get(ctx, clan as u32);
    let count = ctx.rd16(at);
    PICK_INDEX.set(ctx, index);
    PICK_KIND.set(ctx, kind);
    PICK_SIDE.set(ctx, side);
    if kind == 2 {
        PICK_KIND_B.set(ctx, 2);
        PICK_SIDE_B.set(ctx, side);
        PICK_ZERO.set(ctx, 0);
        PICK_FLAG_A.set(ctx, 1);
        PICK_INDEX_B.set(ctx, index);
        PICK_FLAG_B.set(ctx, 1);
    }
    ctx.wr16(at, count.wrapping_sub(1));
}

/// Guest `0x4663eb`: settles the barter of clan `a` with clan `b`. The stock `a` offers goes to
/// `b` (and a human-controlled `a` pays it with [`storage::spend`] first); the stock `b` offers
/// to `a` (the want list of `a`) goes to `a` (a human-controlled `b` pays it). Amounts and theft
/// floors both rise, with 16-bit wrap.
#[port(0x4663eb, frame = 0x20, abi = "eax=a:u8, edx=b:u8", check = 0x4b6d_8571, clobbers = "eax, edx, eflags")]
pub fn settle(ctx: &mut Ctx, a: u8, b: u8) {
    for kind in 0..STOCK_KINDS as u8 {
        let offer_at = OFFER_STOCK + stock_row(a) + kind as u32 * 2;
        if players::controller(ctx, a) == CONTROLLER_HUMAN {
            let amount = ctx.rd16(offer_at);
            storage::spend(ctx, kind, amount, a);
        }
        let e = stock_entry(b as u32, kind as u32);
        let add = ctx.rd16(offer_at);
        let amount = e.amount(ctx).wrapping_add(add);
        let floor = e.theft_floor(ctx).wrapping_add(add);
        e.set_amount(ctx, amount);
        e.set_theft_floor(ctx, floor);
    }
    for kind in 0..STOCK_KINDS as u8 {
        let want_at = WANT_STOCK + stock_row(a) + kind as u32 * 2;
        if players::controller(ctx, b) == CONTROLLER_HUMAN {
            let amount = ctx.rd16(want_at);
            storage::spend(ctx, kind, amount, b);
        }
        let e = stock_entry(a as u32, kind as u32);
        let add = ctx.rd16(want_at);
        let floor = e.theft_floor(ctx).wrapping_add(add);
        let amount = e.amount(ctx).wrapping_add(add);
        e.set_theft_floor(ctx, floor);
        e.set_amount(ctx, amount);
    }
}

/// The value of the units and stock in the two lists of `clan` (`units`, `stocks`), by the price
/// tables.
fn list_value(ctx: &Ctx, clan: u8, units: u32, stocks: u32) -> i32 {
    let mut v = 0i32;
    for i in 0..UNIT_TYPES {
        let n = ctx.rd16(units + unit_row(clan) + i * 2) as i32;
        if n != 0 {
            v = v.wrapping_add((UNIT_PRICE.get(ctx, i) as i32).wrapping_mul(n));
        }
    }
    for i in 0..STOCK_KINDS {
        let n = ctx.rd16(stocks + stock_row(clan) + i * 2) as i32;
        if n != 0 {
            v = v.wrapping_add((STOCK_PRICE.get(ctx, i) as i32).wrapping_mul(n));
        }
    }
    v
}

/// Guest `0x466bac`: values the offer and the want list of `clan` by the price tables, scales one
/// of them by how the partner feels about the clan (attitude plus 100, 40 more when allied, minus
/// 20, in percent) and stores the ratio of the two in percent in [`RATIO`] and the difference in
/// [`TRADE_VALUE`] (want minus offer, wrapping to 16 bits). For an AI clan (controller 2) the
/// want side is scaled by the clan's own attitude to the partner; otherwise the offer side is
/// scaled by the partner's attitude to the clan.
///
/// A scale of zero is a divide error in the original; here it panics.
#[port(0x466bac, frame = 0x18, abi = "eax=clan:u8", check = 0x5e9a_fbe3, clobbers = "eax, eflags")]
pub fn value(ctx: &mut Ctx, clan: u8) {
    let offer = list_value(ctx, clan, OFFER_UNITS, OFFER_STOCK);
    let want = list_value(ctx, clan, WANT_UNITS, WANT_STOCK);
    let ai = players::controller(ctx, clan) == CONTROLLER_AI;
    let partner = PARTNER.get(ctx, clan as u32);
    let attitude = if ai { diplomacy::attitude(ctx, clan, partner) } else { diplomacy::attitude(ctx, partner, clan) };
    let allied = diplomacy::allied(ctx, partner, clan) as i32;
    let scale = (attitude as i32).wrapping_add(100).wrapping_add(allied * 40 - 20);
    let ratio;
    let (offer, want) = if ai {
        let want = want.wrapping_mul(100) / scale;
        ratio = if offer != 0 { want.wrapping_mul(100) / offer } else { 0x64 };
        (offer, want)
    } else {
        let offer = offer.wrapping_mul(scale) / 100;
        ratio = if want != 0 {
            offer.wrapping_mul(100) / want
        } else if offer != 0 {
            0xc8
        } else {
            0
        };
        (offer, want)
    };
    RATIO.set(ctx, clan as u32, ratio as u16);
    TRADE_VALUE.set(ctx, if ai { want.wrapping_sub(offer) } else { offer.wrapping_sub(want) } as u16);
}

/// The address of slot `i` of `clan` in [`SLOTS`].
fn slot_at(clan: u8, i: u32) -> u32 {
    SLOTS + clan as u32 * SLOT_ROW + i * 2
}

/// Guest `0x461e33`: empties the ten slots of the four clans.
#[port(0x461e33, abi = "", check = 0x651b_8ccf, clobbers = "eax, eflags")]
pub fn clear_slots(ctx: &mut Ctx) {
    for clan in 0..4u8 {
        for i in 0..SLOT_COUNT {
            ctx.wr16(slot_at(clan, i), SLOT_EMPTY);
        }
    }
}

/// Guest `0x4611e6`: the first slot of `clan` that is not empty, or [`SLOT_EMPTY`].
#[port(0x4611e6, abi = "eax=clan:u8 -> eax", check = 0xa709_d27d, clobbers = "eflags")]
pub fn first_slot(ctx: &mut Ctx, clan: u8) -> u16 {
    (0..SLOT_COUNT).map(|i| ctx.rd16(slot_at(clan, i))).find(|&v| v != SLOT_EMPTY).unwrap_or(SLOT_EMPTY)
}

/// Guest `0x461e6e`: stores `value` in the first empty slot of `clan`: 1, or 0 when all ten are
/// taken.
#[port(0x461e6e, abi = "eax=clan:u8, edx=value:u16 -> eax", check = 0x7d10_c6b4, clobbers = "edx, eflags")]
pub fn add_slot(ctx: &mut Ctx, clan: u8, value: u16) -> u8 {
    for i in 0..SLOT_COUNT {
        if ctx.rd16(slot_at(clan, i)) == SLOT_EMPTY {
            ctx.wr16(slot_at(clan, i), value);
            return 1;
        }
    }
    0
}

/// The barter partner of each clan (one byte per clan, `0x496f8c`).
const TRADE_PARTNER: u32 = 0x496f8c;

/// Guest `0x4663d6`: resets the barter slots of clan `a` and its partner in [`TRADE_PARTNER`].
#[port(0x4663d6, frame = 0x4, abi = "eax=a:u8", check = 0x2f00_ca08, clobbers = "eax, eflags")]
pub fn reset_partner(ctx: &mut Ctx, a: u8) {
    let b = ctx.rd8(TRADE_PARTNER + a as u32);
    reset_pair(ctx, a, b);
}

/// The member list of building `id` (its group list at +0xc).
fn members(id: u16) -> List {
    Building::at(id as u32).members()
}

/// The building in slot `i` of `clan`'s row of [`SLOTS`] (the row is not range-checked).
fn slot_building(ctx: &mut Ctx, clan: u32, i: u32) -> u16 {
    ctx.rd16(SLOTS.wrapping_add(clan.wrapping_mul(SLOT_ROW)).wrapping_add(i * 2))
}

/// Guest `0x4610a4`: for an AI `clan`, sends members away from its slot buildings. For each
/// building, once per member, the list's first entry is looked at: when it is a unit (kind 1),
/// the first unit of type 9 met over all the buildings is kept, and for any other the list's
/// second entry is removed and that unit's state set to 0 (as in the original, the entry
/// checked is not the one removed, and the member count is not updated).
#[port(0x4610a4, frame = 0x20, abi = "eax=clan:u32", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn release_slot_members(ctx: &mut Ctx, clan: u32) {
    if players::controller(ctx, clan as u8) != CONTROLLER_AI {
        return;
    }
    let mut kept_one = false;
    for i in 0..SLOT_COUNT {
        let id = slot_building(ctx, clan, i);
        if id == SLOT_EMPTY {
            continue;
        }
        let list = members(id);
        buildings::field_0c_addr(ctx, id);
        let n = groups::len_reg(ctx, list) as u16;
        for _ in 0..n {
            if groups::kind_at(ctx, list, 0) as u8 != 1 {
                continue;
            }
            let unit = groups::value_at(ctx, list, 0) as u16;
            if units::kind(ctx, unit).0 as u8 == 9 && !kept_one {
                kept_one = true;
                continue;
            }
            let removed = groups::remove_at(ctx, list, 1);
            units::records::set_state(ctx, removed, 0);
        }
    }
}

/// Guest `0x4612fe`: the first member (in slot order, then list order) of `clan`'s slot
/// buildings whose unit type is `kind`: writes its building to the word at `out` and returns the
/// member value as the list returned it; `0xffff` when there is none.
#[port(
    0x4612fe,
    abi = "eax=clan:u8, edx=kind:u8, ebx=out:u32 -> eax",
    check = 0xb87b_d4e4,
    clobbers = "edx, ebx, eflags"
)]
pub fn find_slot_member(ctx: &mut Ctx, clan: u8, kind: u8, out: u32) -> u32 {
    for i in 0..SLOT_COUNT {
        let id = slot_building(ctx, clan as u32, i);
        if id == SLOT_EMPTY {
            continue;
        }
        let list = members(id);
        buildings::field_0c_addr(ctx, id);
        let n = groups::len_reg(ctx, list) as u16;
        for j in 0..n {
            let value = groups::value_at(ctx, list, j);
            if units::kind(ctx, value as u16).0 as u8 == kind {
                let id = slot_building(ctx, clan as u32, i);
                ctx.wr16(out, id);
                return value;
            }
        }
    }
    0xffff
}

/// Guest `0x46153a`: removes unit `unit` (kind 1 entries) from the member lists of the slot
/// buildings of the owner of building `id`. The scan goes on after a removal without stepping
/// back, so the entry moved into its place is skipped, as in the original.
#[port(0x46153a, frame = 0x1c, abi = "eax=id:u16, edx=unit:u16", check = 0xab50_077d, clobbers = "eax, edx, eflags")]
pub fn remove_from_slots(ctx: &mut Ctx, id: u16, unit: u16) {
    for i in 0..SLOT_COUNT {
        let owner = buildings::owner(ctx, id).0 as u8;
        let slot = slot_building(ctx, owner as u32, i);
        if slot == SLOT_EMPTY {
            continue;
        }
        let list = members(slot);
        buildings::field_0c_addr(ctx, slot);
        let n = groups::len_reg(ctx, list) as u16;
        for j in 0..n {
            if groups::kind_at(ctx, list, j) as u8 == 1 && groups::value_at(ctx, list, j) as u16 == unit {
                groups::remove_at(ctx, list, j);
            }
        }
    }
}

/// Guest `0x461ce5`: hands the units `clan` offers ([`OFFER_UNITS`]) over to owner 200: for
/// each unit type with a count `n`, `n` times, the first member of the clan's first slot
/// building that has the building's owner and that type gets owner 200 and the offered count
/// is lowered by one. The counter is a byte (a count above 255 never ends, as in the original).
#[port(0x461ce5, abi = "eax=clan:u8", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn hand_over_offered_units(ctx: &mut Ctx, clan: u8) {
    for kind in 0..UNIT_TYPES as u8 {
        let at = OFFER_UNITS + unit_row(clan) + kind as u32 * 2;
        let n = ctx.rd16(at);
        if n == 0 {
            continue;
        }
        let mut done: u8 = 0;
        while (done as u16) < n {
            let id = (0..SLOT_COUNT)
                .map(|i| slot_building(ctx, clan as u32, i))
                .find(|&b| b != SLOT_EMPTY)
                .unwrap_or(SLOT_EMPTY);
            if id != SLOT_EMPTY {
                let list = members(id);
                buildings::field_0c_addr(ctx, id);
                let len = groups::len_reg(ctx, list) as u16;
                for j in 0..len {
                    let unit = groups::value_at(ctx, list, j) as u16;
                    let owner = units::records::owner_reg(ctx, unit) as u8;
                    if owner == buildings::owner(ctx, id).0 as u8 && units::kind(ctx, unit).0 as u8 == kind {
                        units::ops::set_owner(ctx, unit, 200);
                        let left = ctx.rd16(at).wrapping_sub(1);
                        ctx.wr16(at, left);
                        break;
                    }
                }
            }
            done = done.wrapping_add(1);
        }
    }
}

/// The trade screen state saved and loaded by [`save_state`] and [`load_state`], in file order:
/// address and byte count.
const SAVED_STATE: [(u32, u32); 47] = [
    (0x4e2906, 2),
    (0x496f80, 2),
    (0x4e2908, 2),
    (0x4e290a, 2),
    (0x4e290c, 2),
    (0x4e290e, 2),
    (0x4e2910, 1),
    (0x4e2911, 1),
    (0x4e2912, 1),
    (0x4e2913, 1),
    (0x4e2914, 1),
    (0x4e2915, 1),
    (0x496f82, 1),
    (0x496f83, 1),
    (0x496f84, 1),
    (0x496f90, 2),
    (0x496f92, 2),
    (0x496fd8, 1),
    (0x496d6c, 0x210),
    (0x4e28f0, 0x16),
    (0x496f88, 4),
    (0x4e2918, 0x10),
    (0x496f8c, 4),
    (0x4e2928, 4),
    (0x4e292c, 4),
    (0x4e2930, 8),
    (0x4e2938, 8),
    (0x4e2940, 8),
    (0x4e2948, 0x10),
    (0x4e2958, 0x10),
    (0x4e2968, 4),
    (0x4e296c, 0x50),
    (0x4e29bc, 0xd0),
    (0x4e2a8c, 0xd0),
    (0x4e2b5c, 0xd0),
    (0x4e2c2c, 0xd0),
    (0x4e2cfc, 0x18),
    (0x4e2d14, 0x18),
    (0x4e2d2c, 0xd0),
    (0x4e2dfc, 0x18),
    (0x4e2e14, 0x68),
    (0x4e2e7c, 4),
    (0x496fd0, 8),
    (0x4e2e80, 4),
    (0x4e2e84, 0xc),
    (0x4e2e90, 0xc),
    (0x4e2e9c, 0xc),
];

/// Guest `0x460b1c`: reads the trade state ([`SAVED_STATE`]) from the open save file.
#[port(0x460b1c, frame = 0x4, abi = "", check = 0xcad9_e769, clobbers = "eax, eflags")]
pub fn load_state(ctx: &mut Ctx) {
    for (addr, n) in SAVED_STATE {
        savefile::read(ctx, addr, n);
    }
}

/// Guest `0x460de0`: writes the trade state ([`SAVED_STATE`]) to the open save file.
#[port(0x460de0, frame = 0x4, abi = "", check = 0xcad9_e769, clobbers = "eax, eflags")]
pub fn save_state(ctx: &mut Ctx) {
    for (addr, n) in SAVED_STATE {
        savefile::write(ctx, addr, n);
    }
}

/// Guest `0x466dd1`: the barter countdown of the screen clan of `clan` (the clan itself when
/// self-only, else its partner) while its state byte is 3: when the trade is open, a word counts
/// up each time the tick counter is a multiple of the period ([`TIMES`]) and the values are
/// compared ([`value`]); when that word reaches 0x11 the trade is dropped ([`reset_pair`], message
/// 0x259) if the ratio is under 100 percent, else both clans' state bytes become 4 (message
/// 0x25a); the message is pushed with kind 0x21.
#[port(0x466dd1, frame = 0x10, abi = "eax=clan:u8", check = 0xfb2a_ab5c, clobbers = "eax, eflags")]
pub fn countdown(ctx: &mut Ctx, clan: u8) {
    let c = if SELF_ONLY.get(ctx, clan as u32) == 1 { clan } else { PARTNER.get(ctx, clan as u32) };
    countdown_of(ctx, c);
}

/// [`countdown`] of the barter whose lists are clan `c`'s.
fn countdown_of(ctx: &mut Ctx, c: u8) {
    if FLAG_4E2E7C.get(ctx, c as u32) != 3 {
        return;
    }
    if OPEN.get(ctx, c as u32) != 0 {
        let tick = crate::layout::TICK_COUNTER.get(ctx);
        let remainder = tick % TIMES.get(ctx) as u32;
        if remainder == 0 {
            let w = WORD_4E2938.get(ctx, c as u32);
            WORD_4E2938.set(ctx, c as u32, w.wrapping_add(1));
        }
        value(ctx, c);
    }
    if WORD_4E2938.get(ctx, c as u32) == 0x11 {
        let partner = PARTNER.get(ctx, c as u32);
        let msg = if RATIO.get(ctx, c as u32) < 100 {
            reset_pair(ctx, c, partner);
            0x259
        } else {
            FLAG_4E2E7C.set(ctx, c as u32, 4);
            FLAG_4E2E7C.set(ctx, partner as u32, 4);
            0x25a
        };
        network::tell(ctx, c, partner, msg);
    }
}
