//! Orders given to a building: which unit it trains or heals, and the payments of a building
//! under construction (P3-016). The routines share one shape: a few state bytes of the building
//! record are set and the unit slot goes to the word at +0x88.

use crate::buildings::area::free_tile_near_corner;
use crate::buildings::threats::has_group_units;
use crate::buildings::upkeep::refresh_fill;
use crate::economy::stock;
use crate::groups;
use crate::layout::buildings::{
    BUILD_UNIT, Building, CLAN_BUILDING, NOVA_COSTS, NOVA_FRAMES, PAID_WORDS, TYPE_8_LIMIT,
};
use crate::layout::economy::{FOOD, METAL_SCRAPS, STONE};
use crate::layout::{TICK_COUNTER, trade};
use crate::port::{Ctx, Mem, port};
use crate::units;
use crate::units::records::{price_out, stat_words_out};

/// Unit type `kind`'s cost words (food, stone, metal scraps): stat words 1, 3 and 2.
fn stat_words(ctx: &mut Ctx, kind: u8) -> (u16, u16, u16) {
    ctx.with_stack(0x10, |ctx, base| {
        stat_words_out(ctx, kind, base, base + 4, base + 8);
        (ctx.rd16(base), ctx.rd16(base + 4), ctx.rd16(base + 8))
    })
}

/// [`stat_words`] as clan `clan` pays ([`price_out`]).
fn price(ctx: &mut Ctx, clan: u8, kind: u8) -> (u16, u16, u16) {
    ctx.with_stack(0x10, |ctx, base| {
        price_out(ctx, clan, kind, base, base + 4, base + 8);
        (ctx.rd16(base), ctx.rd16(base + 4), ctx.rd16(base + 8))
    })
}

/// Guest `0x424de4`: makes building `id` train the first unit of its group list that qualifies.
/// Only when the list holds units that count ([`has_group_units`]) and the building's owner is
/// not flagged in the trade table; the first unit whose type is not 9, or that follows a unit
/// of type 9, is taken, unless the building already has a target. The building goes to state 4,
/// training on, with the unit as target (+0x88), tag the unit's type (+0x7b), the words at +0x7e
/// and +0x80 set to 0x80 and 0 and +0x82 to 0xffab, and the unit gets facing 0xd.
#[port(0x424de4, abi = "eax=id:u16", check = 0xa67b_da61, clobbers = "eax, eflags")]
pub fn start_training_nine(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32);
    let kind = b.kind(ctx);
    if !has_group_units(ctx, b, kind) {
        return;
    }
    if ctx.rd8(trade::FLAG_4E2E7C.addr + b.owner(ctx) as u32) != 0 {
        return;
    }
    let list = b.members();
    let len = groups::len_reg(ctx, list) as u16;
    let mut seen_nine = false;
    let mut at = 0u32;
    let slot = loop {
        if at as u16 >= len {
            return;
        }
        let slot = groups::value_at(ctx, list, at as u16) as u16;
        if units::kind(ctx, slot).0 as u8 != 9 {
            seen_nine = true;
        }
        if seen_nine {
            break slot;
        }
        seen_nine = true;
        at += 1;
    };
    let target = b.target2(ctx);
    if target != 0 && target != 0xffff {
        return;
    }
    b.set_state(ctx, 4);
    b.set_training_active(ctx, 1);
    b.set_field_7e(ctx, 0x80);
    b.set_field_80(ctx, 0);
    b.set_field_82(ctx, 0xffab);
    b.set_target2(ctx, slot);
    units::state::set_facing(ctx, slot, 0xd);
    let kind = units::kind(ctx, slot).0 as u8;
    b.set_tag(ctx, kind);
}

/// Guest `0x424f5c`: makes building `id` train unit `slot` when its group list holds fewer than
/// half of [`TYPE_8_LIMIT`] plus one entries, it is not training and has no target: state 4,
/// training on, the words at +0x7e, +0x80 and +0x82 cleared, the unit as target and its type as
/// tag. EAX is 1 when done; otherwise 0, or the high byte of the target word when it was set
/// (the original leaves it above AL), and, when done, the table pointer bytes of the type
/// lookup above AL.
#[port(0x424f5c, abi = "eax=id:u16, edx=slot:u16 -> eax", check = 0xa591_4702, clobbers = "edx, eflags")]
pub fn start_training(ctx: &mut Ctx, id: u16, slot: u16) -> u32 {
    let b = Building::at(id as u32);
    let len = groups::len_reg(ctx, b.members()) as u16 as i32;
    let limit = (TYPE_8_LIMIT.get(ctx) / 2) as i32 + 1;
    if len >= limit || b.training_active(ctx) != 0 {
        return 0;
    }
    let target = b.target2(ctx);
    if target != 0 && target != 0xffff {
        return target as u32 & !0xff;
    }
    b.set_state(ctx, 4);
    b.set_training_active(ctx, 1);
    b.set_field_7e(ctx, 0);
    b.set_field_80(ctx, 0);
    b.set_field_82(ctx, 0);
    b.set_target2(ctx, slot);
    let (eax, _) = units::kind(ctx, slot);
    b.set_tag(ctx, eax as u8);
    (eax & !0xff) | 1
}

/// Guest `0x425516`: starts building `id` on unit `slot`: state 4, flags +0x7a and +0x74 set, the
/// words at +0x7e, +0x80 and +0x82 cleared, the unit's type as tag and the unit as target. The
/// progress dword (+0x8c) becomes 100 times the unit's word at +0x9a and the owner's
/// [`PAID_WORDS`] entry half the unit type's first stat word times that progress over 10000.
/// Returns 1.
#[port(0x425516, abi = "eax=id:u16, edx=slot:u16 -> eax", check = 0xdee9_7bee, clobbers = "edx, eflags")]
pub fn start_building_unit(ctx: &mut Ctx, id: u16, slot: u16) -> u32 {
    let b = Building::at(id as u32);
    b.set_state(ctx, 4);
    b.set_queue(ctx, 1);
    b.set_training_active(ctx, 1);
    b.set_field_7e(ctx, 0);
    b.set_field_80(ctx, 0);
    b.set_field_82(ctx, 0);
    let kind = units::kind(ctx, slot).0 as u8;
    b.set_tag(ctx, kind);
    b.set_target2(ctx, slot);
    let progress = (units::state::word_9a(ctx, slot) as u16 as u32) * 100;
    b.set_training_progress(ctx, progress);
    let target = b.target2(ctx);
    let kind = units::kind(ctx, target).0 as u8;
    let (first, _, _) = stat_words(ctx, kind);
    let paid = ((first >> 1) as u32).wrapping_mul(b.training_progress(ctx)) / 10000;
    ctx.wr16(PAID_WORDS.addr + b.owner(ctx) as u32 * 2, paid as u16);
    1
}

/// Guest `0x426418`: the step of a building under construction (state byte +0x104): in state 1,
/// once the counter at +0x108 passes [`BUILD_UNIT`] the state becomes 2; otherwise every
/// [`NOVA_FRAMES`] ticks the owner pays [`NOVA_COSTS`] (food, stone; skipped when it cannot,
/// the storage fill refreshed after each payment) and the counter goes up. In state 2 a building
/// that is not flagged at +0x7a gets that flag, its word +0x7e cleared, state 3 and its level
/// (+0x76) cleared. No other state does anything.
#[port(0x426418, abi = "eax=id:u16", check = 0x2862_a70b, clobbers = "eax, eflags")]
pub fn construction_step(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32);
    match b.field_104(ctx) {
        1 => {
            let count = b.amount(ctx);
            if (BUILD_UNIT.get(ctx) as u32) <= count {
                b.set_field_104(ctx, 2);
                return;
            }
            // A zero period is a divide error in the original, hence the panic.
            let phase = TICK_COUNTER.get(ctx) % NOVA_FRAMES.get(ctx) as u32;
            if phase != 0 {
                return;
            }
            let owner = b.owner(ctx);
            let (food, stone) = (NOVA_COSTS.get(ctx, 0), NOVA_COSTS.get(ctx, 1));
            if !stock::can_afford(ctx, food, stone, 0, owner) {
                return;
            }
            stock::take(ctx, FOOD as u8, food, owner as u16);
            refresh_fill(ctx, owner);
            stock::take(ctx, STONE as u8, stone, owner as u16);
            refresh_fill(ctx, owner);
            b.set_field_104(ctx, 1);
            b.set_amount(ctx, count.wrapping_add(1));
        }
        2 => {
            let flag = b.queue(ctx);
            if flag != 0 {
                return;
            }
            b.set_queue(ctx, 1);
            b.set_field_7e(ctx, 0);
            b.set_field_104(ctx, 3);
            b.set_level(ctx, flag);
        }
        _ => {}
    }
}

/// Guest `0x4283e2`: orders a unit of type `kind` from clan `clan`'s selected building
/// ([`CLAN_BUILDING`]): only when the building's type is one of 1, 2, 5, 0xd, 0xf, 0x10, 0x12 and
/// 0x14, it is not training (+0x74) and the clan can pay the unit type's three costs (stat words
/// 1, 3 and 2: food, stone, metal scraps). The costs are taken, the storage fill refreshed after
/// each, and the building goes to state 4 with training on, +0x7a cleared, progress (+0x8c) 1,
/// the type as tag, +0x7e cleared and (but for type 0x14) +0x80 and +0x82 cleared, and +0x7c
/// the free tile near its corner ([`free_tile_near_corner`]).
#[port(0x4283e2, frame = 0x54, abi = "eax=kind:u8, edx=clan:u8", check = 0xf2b2_a815, clobbers = "eax, edx, eflags")]
pub fn order_unit(ctx: &mut Ctx, kind: u8, clan: u8) {
    let id = ctx.rd16(CLAN_BUILDING.addr + clan as u32 * 2);
    order_unit_in(ctx, id, kind, clan);
}

/// [`order_unit`] from building `id`; whether the training began.
pub(super) fn order_unit_in(ctx: &mut Ctx, id: u16, kind: u8, clan: u8) -> bool {
    let b = Building::at(id as u32);
    let (food, stone, metal) = price(ctx, clan, kind);
    if !stock::can_afford(ctx, food, stone, metal, clan) {
        return false;
    }
    if !matches!(b.kind(ctx), 1 | 2 | 5 | 0xd | 0xf | 0x10 | 0x12 | 0x14) || b.training_active(ctx) != 0 {
        return false;
    }
    for (what, amount) in [(FOOD, food), (STONE, stone), (METAL_SCRAPS, metal)] {
        stock::take(ctx, what as u8, amount, clan as u16);
        refresh_fill(ctx, clan);
    }
    b.set_training_active(ctx, 1);
    b.set_queue(ctx, 0);
    b.set_state(ctx, 4);
    b.set_training_progress(ctx, 1);
    b.set_tag(ctx, kind);
    b.set_field_7e(ctx, 0);
    if b.kind(ctx) != 0x14 {
        b.set_field_80(ctx, 0);
        b.set_field_82(ctx, 0);
    }
    // The frame is four pushes and 0x44 bytes of locals; the callee reads stale words of its own.
    let tile = free_tile_near_corner(ctx, id, b.address(), clan as u32 * 6);
    b.set_field_7c(ctx, tile as u16);
    true
}
