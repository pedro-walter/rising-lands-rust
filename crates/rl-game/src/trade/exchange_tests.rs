use super::exchange::*;
use crate::groups::List;
use crate::layout::ai::AiClanB;
use crate::layout::buildings::Building;
use crate::layout::economy::{FOOD, METAL_SCRAPS, STONE, stock};
use crate::layout::trade::*;
use crate::layout::units::{UNITS_PTR, Unit, unit};
use crate::port::Mem;
use crate::port::testing::FlatBackend;

const UNITS: u32 = 0x0080_0000;

/// A building in slot 3 of clan 1 with the given unit slots as group entries of kind 1.
fn building_with(ctx: &mut crate::port::Ctx, members: &[(u16, u8)]) -> List {
    UNITS_PTR.set(ctx, UNITS);
    for i in 0..10 {
        ctx.wr16(SLOTS + 0x14 + i * 2, 0xffff);
    }
    ctx.wr16(SLOTS + 0x14, 3);
    let list = Building::at(3).members();
    list.set_len(ctx, 0);
    for (id, kind) in members {
        crate::groups::add(ctx, list, 1, *id);
        unit(ctx, *id as u32).set_kind(ctx, *kind);
        Unit::from_addr(UNITS).offset(*id as i32).set_squad(ctx, 0xffff_ffff);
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
    list.set_len(&mut ctx, 0);
    ctx.wr16(TAKEN_UNITS_A, 6);
    for i in 1..8 {
        ctx.wr16(TAKEN_UNITS_A + i * 2, 0xffff);
        ctx.wr16(TAKEN_UNITS_B + i * 2, 0xffff);
    }
    ctx.wr16(TAKEN_UNITS_B, 7);
    give_units_a(&mut ctx, 1);
    give_units_b(&mut ctx, 1);
    assert_eq!(list.len(&ctx), 2);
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

#[test]
fn a_hopeless_or_desperate_ai_only_drops_from_the_short_list() {
    for (d1c, long_list_used) in [(0, true), (1, false), (2, true), (3, false)] {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        AiClanB::at(0).set_d1c(&mut ctx, d1c);
        // The nine types are 0..9, the four 9..13; the other side shows all of them.
        for i in 0..9 {
            ctx.wr16(AI_DROP_A + i * 2, i as u16);
        }
        for i in 0..4 {
            ctx.wr16(AI_DROP_B + i * 2, 9 + i as u16);
        }
        for t in 0..13 {
            ctx.wr8(GIVEN_FLAGS + 26 + t, 1);
            ctx.wr16(GIVEN_UNITS + t * 2, 2);
        }
        ai_pick_items(&mut ctx, 0, 1);
        let dropped: Vec<u32> = (0..13).filter(|t| ctx.rd16(GIVEN_UNITS + t * 2) == 0).collect();
        assert!(!dropped.is_empty() && dropped.len() <= 3, "{dropped:?}");
        assert_eq!(dropped[0] < 9, long_list_used, "d1c {d1c}");
    }
}

#[test]
fn an_ai_short_of_food_or_stone_keeps_its_miners_or_masons_at_home() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    crate::players::alloc_players(&mut ctx);
    for t in [5, 7] {
        ctx.wr8(GIVEN_FLAGS + t, 1);
        ctx.wr16(GIVEN_UNITS + t * 2, 2);
    }
    // Wants 50 food and 30 stone and 20 scraps; holds more food than that.
    for (k, v) in [50, 30, 20].into_iter().enumerate() {
        AiClanB::at(0).set_quad(&mut ctx, k as u32, v);
    }
    stock(0, FOOD).set_amount(&mut ctx, 60);
    stock(0, STONE).set_amount(&mut ctx, 29);
    // The other side holds little: the requests are capped at that.
    stock(1, METAL_SCRAPS).set_amount(&mut ctx, 3);
    ai_pick_items(&mut ctx, 0, 1);
    assert_eq!((ctx.rd8(GIVEN_FLAGS + 5), ctx.rd16(GIVEN_UNITS + 10)), (1, 2));
    assert_eq!((ctx.rd8(GIVEN_FLAGS + 7), ctx.rd16(GIVEN_UNITS + 14)), (0, 0));
    let want = |ctx: &crate::port::Ctx| [0, 2, 4].map(|at| ctx.rd16(WANT_STOCK + at));
    // The pick goes to the side the clan is on.
    let offer = [0, 2, 4].map(|at| ctx.rd16(OFFER_STOCK + at));
    assert_eq!((offer, want(&ctx)), ([0; 3], [0; 3]));
}

#[test]
fn an_ai_asks_for_what_it_misses_up_to_what_the_other_side_holds() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for (k, v) in [50, 30, 20].into_iter().enumerate() {
        AiClanB::at(0).set_quad(&mut ctx, k as u32, v);
    }
    SIDE.set(&mut ctx, 0, 1);
    PARTNER.set(&mut ctx, 0, 1);
    crate::players::alloc_players(&mut ctx);
    crate::layout::players::player(1).set_controller(&mut ctx, 1);
    stock(0, FOOD).set_amount(&mut ctx, 40);
    for (kind, have) in [(METAL_SCRAPS, 3), (FOOD, 100), (STONE, 100)] {
        stock(1, kind).set_amount(&mut ctx, have);
    }
    ai_pick_items(&mut ctx, 0, 1);
    // Scraps 20 capped at 3, food 50 - 40, stone 30.
    assert_eq!([0, 2, 4].map(|at| ctx.rd16(WANT_STOCK + at)), [3, 10, 30]);
}

#[test]
fn a_type_nine_stays_while_others_leave_and_squad_members_leave_their_squad() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    building_with(&mut ctx, &[(5, 9), (6, 4), (7, 4), (8, 4)]);
    for i in 0..8 {
        ctx.wr16(TAKEN_UNITS_A + i * 2, 0xffff);
    }
    take_units_a(&mut ctx, 1);
    assert_eq!(ctx.rd16(TAKEN_UNITS_A), 6);
    assert_eq!(ctx.rd16(TAKEN_UNITS_A + 2), 7);
}

#[test]
fn an_empty_slot_row_gives_and_finds_nothing() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for i in 0..10 {
        ctx.wr16(SLOTS + 0x14 + i * 2, 0xffff);
    }
    ctx.wr16(TAKEN_UNITS_A, 6);
    give_units_a(&mut ctx, 1);
    assert_eq!(nth_unit_of_kind(&mut ctx, 1, 0, 1), 0);
}
