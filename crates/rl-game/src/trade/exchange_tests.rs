use super::exchange::*;
use crate::layout::buildings::Building;
use crate::layout::economy::{FOOD, METAL_SCRAPS, STONE, stock};
use crate::layout::trade::*;
use crate::layout::units::{UNITS_PTR, unit};
use crate::port::Mem;
use crate::port::testing::FlatBackend;

const UNITS: u32 = 0x0080_0000;

/// A building in slot 3 of clan 1 with the given unit slots as group entries of kind 1.
fn building_with(ctx: &mut crate::port::Ctx, members: &[(u16, u8)]) -> u32 {
    UNITS_PTR.set(ctx, UNITS);
    for i in 0..10 {
        ctx.wr16(SLOTS + 0x14 + i * 2, 0xffff);
    }
    ctx.wr16(SLOTS + 0x14, 3);
    let list = Building::at(3).addr + 0xc;
    ctx.wr16(list, 0);
    for (id, kind) in members {
        crate::groups::add(ctx, list, 1, *id);
        unit(ctx, *id as u32).set_kind(ctx, *kind);
        ctx.wr32(UNITS + *id as u32 * 0x114 + 0x10c, 0xffff_ffff);
    }
    list
}

#[test]
fn nth_unit_counts_members_of_a_type() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    building_with(&mut ctx, &[(5, 4), (6, 7), (7, 4)]);
    assert_eq!(nth_unit_of_kind(&mut ctx, 1, 4, 0x1_0002), 0x1_0001);
    assert_eq!(nth_unit_of_kind(&mut ctx, 1, 4, 3), 0);
    assert_eq!(nth_unit_of_kind(&mut ctx, 1, 7, 1), 1);
}

#[test]
fn cannot_afford_checks_both_sides() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    PARTNER.set(&mut ctx, 0, 1);
    PARTNER.set(&mut ctx, 1, 0);
    assert_eq!(cannot_afford(&mut ctx, 0) & 0xff, 0);
    ctx.wr16(OFFER_STOCK + 6 + 2, 5);
    assert_eq!(cannot_afford(&mut ctx, 0) & 0xff, 1);
    stock(1, FOOD).set_amount(&mut ctx, 9);
    assert_eq!(cannot_afford(&mut ctx, 0) & 0xff, 0);
    ctx.wr16(WANT_STOCK + 6 + 4, 5);
    SELF_ONLY.set(&mut ctx, 2, 1);
    assert_eq!(cannot_afford(&mut ctx, 0) & 0xff, 1);
    // Self-only: the clan's own entries, the partner of the partner on the second.
    assert_eq!(cannot_afford(&mut ctx, 2) & 0xff, 0);
}

#[test]
fn taken_units_are_listed_and_given_back() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let list = building_with(&mut ctx, &[(5, 9), (6, 9), (7, 4), (8, 4)]);
    // A squad link on the unit that comes out.
    take_units_a(&mut ctx, 1);
    assert_eq!(ctx.rd16(TAKEN_UNITS_A), 6);
    take_units_b(&mut ctx, 1);
    assert_ne!(ctx.rd16(TAKEN_UNITS_B), 0xffff);
    ctx.wr16(list, 0);
    ctx.wr16(TAKEN_UNITS_A, 6);
    for i in 1..8 {
        ctx.wr16(TAKEN_UNITS_A + i * 2, 0xffff);
        ctx.wr16(TAKEN_UNITS_B + i * 2, 0xffff);
    }
    ctx.wr16(TAKEN_UNITS_B, 7);
    give_units_a(&mut ctx, 1);
    give_units_b(&mut ctx, 1);
    assert_eq!(ctx.rd16(list), 2);
}

#[test]
fn ai_pick_drops_flagged_units_and_asks_for_the_missing_stock() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for i in 0..9 {
        ctx.wr16(AI_DROP_A + i * 2, i as u16);
    }
    for i in 0..4 {
        ctx.wr16(AI_DROP_B + i * 2, 9 + i as u16);
    }
    for clan in [0u32, 1] {
        for t in 0..13 {
            ctx.wr8(GIVEN_FLAGS + clan * 0x1a + t, 1);
            ctx.wr16(GIVEN_UNITS + clan * 0x34 + t * 2, 2);
        }
    }
    for kind in [FOOD, STONE, METAL_SCRAPS] {
        stock(1, kind).set_amount(&mut ctx, 40);
    }
    ai_pick_items(&mut ctx, 0, 1);
    // One to three of the types are dropped from clan 0's side, in table order.
    let dropped = (0..13).filter(|t| ctx.rd16(GIVEN_UNITS + *t * 2) == 0).count();
    assert!((1..=3).contains(&dropped), "{dropped}");
}
