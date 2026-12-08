//! What the barter does with units and stock between clans: the AI's choice of items to drop and
//! to ask for, the counts and affordability checks, and the moves of units between the slot
//! buildings and the two holding lists (P3-031). Roles are inferred from the callers (all in the
//! barter driver `0x466533`) and *unverified* in play.

use crate::ai;
use crate::buildings;
use crate::economy::stock;
use crate::groups;
use crate::layout::ai::AiClanB;
use crate::layout::buildings::Building;
use crate::layout::economy::{FOOD, METAL_SCRAPS, STONE, stock as stock_entry};
use crate::layout::trade::*;
use crate::layout::units::{UNITS_PTR, unit};
use crate::port::{Ctx, Mem, port};
use crate::rng;
use crate::units;

/// The amount of stock `kind` that `clan` holds.
fn amount(ctx: &Ctx, clan: u32, kind: u32) -> u16 {
    stock_entry(clan, kind).amount(ctx)
}

/// Whether item `t` of the given unit flags of `row` (a clan's offset into [`GIVEN_FLAGS`]) is set.
fn flagged(ctx: &Ctx, row: u32, t: u32) -> bool {
    ctx.rd8(GIVEN_FLAGS.wrapping_add(t).wrapping_add(row)) != 0
}

/// Drops item `t` from what `a` gives: the pick, then its flag and unit count cleared.
fn drop_item(ctx: &mut Ctx, a: u32, t: u32) {
    super::flow::pick_add(ctx, a as u8, 1, t as u8);
    ctx.wr8(GIVEN_FLAGS.wrapping_add(t).wrapping_add(a.wrapping_mul(0x1a)), 0);
    ctx.wr16(GIVEN_UNITS.wrapping_add(a.wrapping_mul(0x34)).wrapping_add(t * 2), 0);
}

/// The shortfall of `quad` (dword `k` of the second AI record of `a`) over `have`, floored at 0.
fn shortfall(quad: u32, have: u16) -> i32 {
    let d = (quad as i32).wrapping_sub(have as i32);
    if d > 0 { d } else { 0 }
}

/// Guest `0x460341`: the AI `a` answers the barter with `b`: a random one to three of the types
/// it gives that `b` shows as given are dropped (the list of nine types first, unless the second
/// AI record's d1c says 1 or 3, then the list of four; running out of the count ends the whole
/// call in the first list, only the loop in the second), the given flags and counts of types 5
/// and 7 are dropped when the AI wants more food or stone than it has, and then the stock it
/// misses (metal, food, stone) is asked for, each capped at what `b` holds.
#[port(0x460341, frame = 0x144, abi = "eax=a:u32, edx=b:u32", check = 0xe6b0_cca4, clobbers = "eax, edx, eflags")]
pub fn ai_pick_items(ctx: &mut Ctx, a: u32, b: u32) {
    let mut left = rng::rand(ctx) % 3 + 1;
    let d1c = ai::d1c(ctx, a);
    let (row_a, row_b) = (a.wrapping_mul(0x1a), b.wrapping_mul(0x1a));
    if d1c != 1 && d1c != 3 {
        for k in (0..0x12u32).step_by(2) {
            let t = ctx.rd16(AI_DROP_A + k) as u32;
            if flagged(ctx, row_b, t) {
                if left == 0 {
                    return;
                }
                drop_item(ctx, a, t);
                left -= 1;
            }
        }
    }
    for k in (0..8u32).step_by(2) {
        let t = ctx.rd16(AI_DROP_B + k) as u32;
        if flagged(ctx, row_b, t) {
            if left == 0 {
                break;
            }
            drop_item(ctx, a, t);
            left -= 1;
        }
    }
    let ca = a & 0xff;
    let cb = b & 0xff;
    let rec = AiClanB::at(a);
    let (q0, q1, q2) = (rec.quad(ctx, 0), rec.quad(ctx, 1), rec.quad(ctx, 2));
    if shortfall(q0, amount(ctx, ca, FOOD)) != 0 {
        ctx.wr8(GIVEN_FLAGS.wrapping_add(5).wrapping_add(row_a), 0);
        ctx.wr16(GIVEN_UNITS.wrapping_add(a.wrapping_mul(0x34)).wrapping_add(0xa), 0);
    }
    if shortfall(q1, amount(ctx, ca, STONE)) != 0 {
        ctx.wr8(GIVEN_FLAGS.wrapping_add(7).wrapping_add(row_a), 0);
        ctx.wr16(GIVEN_UNITS.wrapping_add(a.wrapping_mul(0x34)).wrapping_add(0xe), 0);
    }
    let mut metal = shortfall(q2, amount(ctx, ca, METAL_SCRAPS));
    let mut food = shortfall(q0, amount(ctx, ca, FOOD));
    let mut stone = shortfall(q1, amount(ctx, ca, STONE));
    for (want, kind) in [(&mut metal, METAL_SCRAPS), (&mut food, FOOD), (&mut stone, STONE)] {
        let have = amount(ctx, cb, kind);
        if *want > have as i32 {
            *want = have as i32;
        }
    }
    for (item, count) in [(0u8, metal), (1, food), (2, stone)] {
        for _ in 0..count {
            super::flow::pick_add(ctx, a as u8, 2, item);
        }
    }
}

/// Guest `0x4649a7`: whether the `n`th unit of type `kind` (counting the members of the slot
/// buildings of `clan`, in order) exists: `n` and the low byte of the result are 1 then; the
/// other bytes of EAX hold the upper bytes of `n` when found and 0 when not.
#[port(
    0x4649a7,
    abi = "eax=clan:u16, edx=kind:u16, ebx=n:u32 -> eax",
    check = 0xafff_6f82,
    clobbers = "edx, ebx, eflags"
)]
pub fn nth_unit_of_kind(ctx: &mut Ctx, clan: u16, kind: u16, n: u32) -> u32 {
    let mut count: u16 = 0;
    for i in 0..10u32 {
        let slot = ctx.rd16(SLOTS + clan as u32 * 0x14 + i * 2);
        if slot == 0xffff {
            continue;
        }
        let list = Building::at(slot as u32).addr.wrapping_add(0xc);
        buildings::field_0c_addr(ctx, slot);
        let len = groups::len(ctx, list);
        let mut j: u16 = 0;
        while j < len {
            if groups::kind_at(ctx, list, j) & 0xff == 1 {
                let v = groups::value_at(ctx, list, j) as u16;
                if kind == unit(ctx, v as u32).kind(ctx) as u16 {
                    count = count.wrapping_add(1);
                    if count == n as u16 {
                        return (n & !0xff) | 1;
                    }
                }
            }
            j = j.wrapping_add(1);
        }
    }
    0
}

/// Guest `0x464ba2`: 1 in AL when either side of the barter of `clan` could not be paid: the
/// partner of `clan` (itself when its self-only flag is 1) must hold what it offers and the
/// partner of that one what it asks for. The rest of EAX is the table offset of the last
/// affordability check, as that call left it.
#[port(0x464ba2, frame = 0x1c, abi = "eax=clan:u8 -> eax", check = 0xae56_2cae, clobbers = "eflags")]
pub fn cannot_afford(ctx: &mut Ctx, clan: u8) -> u32 {
    let c = clan as u32;
    let p1 = if SELF_ONLY.get(ctx, c) == 1 { clan } else { PARTNER.get(ctx, c) };
    let p2 = ctx.rd8(PARTNER.at(p1 as u32));
    let row = p1 as u32 * 6;
    let mut flag = 0u8;
    let (metal, food, stone) =
        (ctx.rd16(OFFER_STOCK + row), ctx.rd16(OFFER_STOCK + row + 2), ctx.rd16(OFFER_STOCK + row + 4));
    if !stock::can_afford(ctx, food, stone, metal, p1) {
        flag = 1;
    }
    let (metal, food, stone) =
        (ctx.rd16(WANT_STOCK + row), ctx.rd16(WANT_STOCK + row + 2), ctx.rd16(WANT_STOCK + row + 4));
    let eax = stock::can_afford_reg(ctx, food as u32, stone, metal, p2);
    if eax as u8 == 0 {
        flag = 1;
    }
    (eax & !0xff) | flag as u32
}

/// Takes unit members out of the slot buildings of `clan` into the eight words at `out`: the
/// first of the group list being a unit (the first of type 9 is kept, once) takes the entry at
/// index 1 of that list, removes it from its AI squad if it is in one and records its slot.
fn take_units(ctx: &mut Ctx, clan: u8, out: u32) {
    let mut kept_type_9 = false;
    let mut n: u16 = 0;
    for i in 0..10u32 {
        let slot = ctx.rd16(SLOTS + clan as u32 * 0x14 + i * 2);
        if slot == 0xffff {
            continue;
        }
        let list = Building::at(slot as u32).addr.wrapping_add(0xc);
        buildings::field_0c_addr(ctx, slot);
        let len = groups::len(ctx, list);
        let mut j: u16 = 0;
        while j < len {
            if groups::kind_at(ctx, list, 0) & 0xff == 1 {
                let v = groups::value_at(ctx, list, 0) as u16;
                let kind = unit(ctx, v as u32).kind(ctx);
                if kind == 9 && !kept_type_9 {
                    kept_type_9 = true;
                    j = j.wrapping_add(1);
                    continue;
                }
                let id = groups::remove_at(ctx, list, 1);
                let squad = ctx.rd32(UNITS_PTR.get(ctx).wrapping_add(id as u32 * 0x114).wrapping_add(0x10c));
                if squad != 0xffff_ffff {
                    ai::squads::remove_unit(ctx, squad, id);
                }
                ctx.wr16(out + n as u32 * 2, id);
                n = n.wrapping_add(1);
                if n >= 8 {
                    return;
                }
            }
            j = j.wrapping_add(1);
        }
    }
}

/// Guest `0x465fa1`: [`take_units`] of `clan` into the first holding list ([`TAKEN_UNITS_A`]).
#[port(0x465fa1, abi = "eax=clan:u8", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn take_units_a(ctx: &mut Ctx, clan: u8) {
    take_units(ctx, clan, TAKEN_UNITS_A);
}

/// Guest `0x4660bb`: [`take_units`] of `clan` into the second holding list ([`TAKEN_UNITS_B`]).
#[port(0x4660bb, frame = 0x30, abi = "eax=clan:u8", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn take_units_b(ctx: &mut Ctx, clan: u8) {
    take_units(ctx, clan, TAKEN_UNITS_B);
}

/// Gives the units listed at `from` (eight words, 0xffff for none) to the slot buildings of
/// `clan`: each becomes owned by the owner of the slot's building and is added to its group list.
/// The loop over the eight words restarts for each slot building.
fn give_units(ctx: &mut Ctx, clan: u8, from: u32) {
    for i in 0..10u32 {
        let slot = ctx.rd16(SLOTS + clan as u32 * 0x14 + i * 2);
        if slot == 0xffff {
            continue;
        }
        let list = Building::at(slot as u32).addr.wrapping_add(0xc);
        for j in 0..8u32 {
            let v = ctx.rd16(from + j * 2);
            if v == 0xffff {
                continue;
            }
            let owner = buildings::owner(ctx, slot).0 as u8;
            units::ops::set_owner(ctx, v, owner);
            groups::add(ctx, list, 1, v);
        }
    }
}

/// Guest `0x4661da`: [`give_units`] of the units in [`TAKEN_UNITS_B`] to `clan`.
#[port(0x4661da, abi = "eax=clan:u8", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn give_units_b(ctx: &mut Ctx, clan: u8) {
    give_units(ctx, clan, TAKEN_UNITS_B);
}

/// Guest `0x46629a`: [`give_units`] of the units in [`TAKEN_UNITS_A`] to `clan`.
#[port(0x46629a, abi = "eax=clan:u8", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn give_units_a(ctx: &mut Ctx, clan: u8) {
    give_units(ctx, clan, TAKEN_UNITS_A);
}
