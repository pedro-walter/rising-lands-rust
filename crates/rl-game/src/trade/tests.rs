use super::*;
use crate::layout::economy::{FOOD, METAL_SCRAPS, STONE, stock};
use crate::layout::players::{CONTROLLER_AI, CONTROLLER_HUMAN, PLAYERS_PTR, player};
use crate::port::testing::FlatBackend;

fn ctx_with_players(b: &mut FlatBackend) -> Ctx<'_> {
    let mut ctx = b.ctx();
    PLAYERS_PTR.set(&mut ctx, 0x40_6000);
    ctx
}

#[test]
fn slots_reset_and_partners() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for clan in 0..4 {
        PARTNER.set(&mut ctx, clan, 1);
        SELF_ONLY.set(&mut ctx, clan, 1);
        RATIO.set(&mut ctx, clan, 77);
    }
    reset_all(&mut ctx);
    for clan in 0..4 {
        assert_eq!((PARTNER.get(&ctx, clan), OPEN.get(&ctx, clan), SELF_ONLY.get(&ctx, clan)), (0xff, 1, 0));
        assert_eq!((RATIO.get(&ctx, clan), WORD_4E2938.get(&ctx, clan), FLAG_4E2E7C.get(&ctx, clan)), (0, 0, 0));
    }
    PARTNER.set(&mut ctx, 2, 3);
    PARTNER.set(&mut ctx, 3, 2);
    SELF_ONLY.set(&mut ctx, 3, 1);
    assert_eq!((partner_or_self(&mut ctx, 2), partner_or_self(&mut ctx, 3)), (3, 3));
    reset_pair(&mut ctx, 2, 3);
    assert_eq!((PARTNER.get(&ctx, 2), PARTNER.get(&ctx, 3), SELF_ONLY.get(&ctx, 3)), (0xff, 0xff, 0));
    PARTNER.set(&mut ctx, 1, 0);
    clear_partners(&mut ctx);
    assert_eq!(PARTNER.get(&ctx, 1), 0xff);
    set_side(&mut ctx, 1, 5);
    assert_eq!(SIDE.get(&ctx, 1), 5);
}

#[test]
fn can_add_counts_distinct_items_per_side() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    assert!(can_add(&mut ctx, 1, 0, 0), "an empty offer takes anything");
    for i in 0..5 {
        ctx.wr16(OFFER_UNITS + UNIT_ROW + i * 2, 3);
    }
    assert!(can_add(&mut ctx, 1, 0, 0));
    ctx.wr16(OFFER_STOCK + STOCK_ROW + 2, 9);
    assert!(!can_add(&mut ctx, 1, 0, 0), "six distinct items fill it");
    // Mode 2 finds an entry of the stock list; mode 1 one of the given-units list.
    assert!(can_add(&mut ctx, 1, 1, 2));
    assert!(!can_add(&mut ctx, 1, 2, 2));
    ctx.wr16(GIVEN_UNITS + UNIT_ROW + 8, 1);
    assert!(can_add(&mut ctx, 1, 4, 1));
    assert_eq!(can_add_reg(&mut ctx, 0xabcd_ef01, 4, 1) >> 8, 0xabcdef, "a hit keeps the high bits");
    // The want side is chosen by SIDE.
    SIDE.set(&mut ctx, 1, 1);
    assert!(can_add(&mut ctx, 1, 0, 9));
    ctx.wr16(WANT_STOCK + STOCK_ROW + 4, 1);
    assert!(can_add(&mut ctx, 1, 2, 2));
}

#[test]
fn taking_offered_and_wanted_entries_fills_the_pick_records() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    SIDE.set(&mut ctx, 2, 7);
    ctx.wr16(OFFER_UNITS + 2 * UNIT_ROW + 6, 2);
    ctx.wr16(OFFER_STOCK + 2 * STOCK_ROW + 4, 5);
    // Entry 0 is the unit (type 3), entry 1 the stock (kind 2).
    take_offered(&mut ctx, 2, 0);
    assert_eq!(ctx.rd16(OFFER_UNITS + 2 * UNIT_ROW + 6), 1);
    assert_eq!(ctx.rd16(GIVEN_UNITS + 2 * UNIT_ROW + 6), 1);
    assert_eq!((PICK_KIND.get(&ctx), PICK_INDEX.get(&ctx), PICK_SIDE.get(&ctx)), (1, 3, 7));
    assert_eq!((PICK_FLAG_A.get(&ctx), PICK_KIND_B.get(&ctx), PICK_INDEX_B.get(&ctx)), (1, 1, 3));
    take_offered(&mut ctx, 2, 1);
    assert_eq!(ctx.rd16(OFFER_STOCK + 2 * STOCK_ROW + 4), 4);
    assert_eq!(ctx.rd16(GIVEN_STOCK + 2 * STOCK_ROW + 4), 1);
    assert_eq!((PICK_KIND.get(&ctx), PICK_INDEX.get(&ctx), PICK_KIND_B.get(&ctx), PICK_SIDE_B.get(&ctx)), (2, 2, 2, 7));
    take_offered(&mut ctx, 2, 9);
    assert_eq!(ctx.rd16(OFFER_STOCK + 2 * STOCK_ROW + 4), 4, "no such entry");

    ctx.wr16(WANT_UNITS + 2 * UNIT_ROW + 2, 4);
    ctx.wr16(WANT_STOCK + 2 * STOCK_ROW, 8);
    PICK_FLAG_A.set(&mut ctx, 0);
    take_wanted(&mut ctx, 2, 0);
    assert_eq!(ctx.rd16(WANT_UNITS + 2 * UNIT_ROW + 2), 3);
    assert_eq!((PICK_KIND.get(&ctx), PICK_INDEX.get(&ctx), PICK_FLAG_A.get(&ctx)), (1, 1, 0));
    take_wanted(&mut ctx, 2, 1);
    assert_eq!(ctx.rd16(WANT_STOCK + 2 * STOCK_ROW), 7);
    assert_eq!((PICK_KIND.get(&ctx), PICK_INDEX.get(&ctx), PICK_FLAG_A.get(&ctx)), (2, 0, 1));
    take_wanted(&mut ctx, 2, 5);
    assert_eq!(ctx.rd16(WANT_STOCK + 2 * STOCK_ROW), 7);
}

#[test]
fn settling_moves_stock_and_charges_human_clans() {
    let mut b = FlatBackend::default();
    let mut ctx = ctx_with_players(&mut b);
    player(&ctx, 0).set_controller(&mut ctx, CONTROLLER_HUMAN);
    player(&ctx, 1).set_controller(&mut ctx, CONTROLLER_AI);
    player(&ctx, 0).set_ally_mask(&mut ctx, 0);
    for kind in [METAL_SCRAPS, FOOD, STONE] {
        for clan in [0, 1] {
            stock(clan, kind).set_amount(&mut ctx, 100);
            stock(clan, kind).set_theft_floor(&mut ctx, 50);
        }
    }
    ctx.wr16(OFFER_STOCK + 2, 30);
    ctx.wr16(WANT_STOCK + 2, 7);
    settle(&mut ctx, 0, 1);
    // Clan 0 (human) pays 30 food, clan 1 gets it; clan 0 gets 7 food, the AI clan 1 pays nothing.
    assert_eq!((stock(0, FOOD).amount(&ctx), stock(0, FOOD).theft_floor(&ctx)), (100 - 30 + 7, 50 - 30 + 7));
    assert_eq!((stock(1, FOOD).amount(&ctx), stock(1, FOOD).theft_floor(&ctx)), (130, 80));
    assert_eq!(stock(1, STONE).amount(&ctx), 100);
}

#[test]
fn values_scale_by_attitude_and_alliance() {
    let mut b = FlatBackend::default();
    let mut ctx = ctx_with_players(&mut b);
    for i in 0..UNIT_TYPES {
        UNIT_PRICE.set(&mut ctx, i, 10);
    }
    for i in 0..STOCK_KINDS {
        STOCK_PRICE.set(&mut ctx, i, 2);
    }
    // Clan 1 offers 3 units and 10 food (value 50); it wants 20 stone (value 40).
    ctx.wr16(OFFER_UNITS + UNIT_ROW + 4, 3);
    ctx.wr16(OFFER_STOCK + STOCK_ROW + 2, 10);
    ctx.wr16(WANT_STOCK + STOCK_ROW + 4, 20);
    PARTNER.set(&mut ctx, 1, 0);
    player(&ctx, 1).set_controller(&mut ctx, CONTROLLER_HUMAN);
    crate::diplomacy::set_attitude(&mut ctx, 0, 1, 20);
    // Scale 20 + 100 - 20 = 100: the offer keeps its value of 50 against 40.
    value(&mut ctx, 1);
    assert_eq!((RATIO.get(&ctx, 1), TRADE_VALUE.get(&ctx)), (125, 10));
    // Allied: 140 percent, 70 against 40.
    player(&ctx, 0).set_ally_mask(&mut ctx, 2);
    value(&mut ctx, 1);
    assert_eq!((RATIO.get(&ctx, 1), TRADE_VALUE.get(&ctx)), (175, 30));
    // Nothing wanted: 200 if something is offered.
    ctx.wr16(WANT_STOCK + STOCK_ROW + 4, 0);
    value(&mut ctx, 1);
    assert_eq!((RATIO.get(&ctx, 1), TRADE_VALUE.get(&ctx)), (0xc8, 70));
    ctx.wr16(OFFER_UNITS + UNIT_ROW + 4, 0);
    ctx.wr16(OFFER_STOCK + STOCK_ROW + 2, 0);
    value(&mut ctx, 1);
    assert_eq!((RATIO.get(&ctx, 1), TRADE_VALUE.get(&ctx)), (0, 0));

    // An AI clan scales the want side by its own attitude to the partner.
    player(&ctx, 1).set_controller(&mut ctx, CONTROLLER_AI);
    player(&ctx, 0).set_ally_mask(&mut ctx, 0);
    crate::diplomacy::set_attitude(&mut ctx, 1, 0, -20);
    ctx.wr16(WANT_STOCK + STOCK_ROW + 4, 20);
    ctx.wr16(OFFER_STOCK + STOCK_ROW + 2, 10);
    value(&mut ctx, 1);
    // Scale -20 + 100 - 20 = 60 (clan 1 does not ally clan 0): want 40 * 100 / 60 = 66 against 20.
    assert_eq!((RATIO.get(&ctx, 1), TRADE_VALUE.get(&ctx)), (330, 46));
    ctx.wr16(OFFER_STOCK + STOCK_ROW + 2, 0);
    value(&mut ctx, 1);
    assert_eq!(RATIO.get(&ctx, 1), 0x64);
}

#[test]
fn word_slots_fill_in_order() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    clear_slots(&mut ctx);
    assert_eq!(first_slot(&mut ctx, 3), SLOT_EMPTY);
    assert_eq!(add_slot(&mut ctx, 3, 0x1234), 1);
    assert_eq!(add_slot(&mut ctx, 3, 5), 1);
    assert_eq!(first_slot(&mut ctx, 3), 0x1234);
    assert_eq!(ctx.rd16(SLOTS + 3 * SLOT_ROW + 2), 5);
    for _ in 0..8 {
        add_slot(&mut ctx, 3, 9);
    }
    assert_eq!(add_slot(&mut ctx, 3, 9), 0, "all ten taken");
    assert_eq!(first_slot(&mut ctx, 2), SLOT_EMPTY);
}

#[test]
fn countdown_ends_a_trade_at_a_good_ratio_in_the_state_4_for_both_clans() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    SELF_ONLY.set(&mut ctx, 0, 1);
    PARTNER.set(&mut ctx, 0, 1);
    OPEN.set(&mut ctx, 0, 0);
    crate::layout::messages::MSG_FULL.set(&mut ctx, 1);
    // Another state does nothing.
    WORD_4E2938.set(&mut ctx, 0, 0x11);
    RATIO.set(&mut ctx, 0, 100);
    countdown(&mut ctx, 0);
    assert_eq!((FLAG_4E2E7C.get(&ctx, 0), FLAG_4E2E7C.get(&ctx, 1)), (0, 0));
    FLAG_4E2E7C.set(&mut ctx, 0, 3);
    countdown(&mut ctx, 0);
    assert_eq!((FLAG_4E2E7C.get(&ctx, 0), FLAG_4E2E7C.get(&ctx, 1)), (4, 4));
}

#[test]
fn countdown_counts_up_on_the_period_when_open() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    SELF_ONLY.set(&mut ctx, 2, 1);
    FLAG_4E2E7C.set(&mut ctx, 2, 3);
    OPEN.set(&mut ctx, 2, 1);
    TIMES.set(&mut ctx, 10);
    crate::layout::TICK_COUNTER.set(&mut ctx, 20);
    countdown(&mut ctx, 2);
    assert_eq!(WORD_4E2938.get(&ctx, 2), 1);
    crate::layout::TICK_COUNTER.set(&mut ctx, 21);
    countdown(&mut ctx, 2);
    assert_eq!(WORD_4E2938.get(&ctx, 2), 1);
}
