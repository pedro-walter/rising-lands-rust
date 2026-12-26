use super::barter_world::*;
use super::swap::*;
use super::wants::fill_wants;
use crate::buildings::table_addr;
use crate::layout::TICK_COUNTER;
use crate::layout::economy::{FOOD, METAL_SCRAPS, STONE, stock};
use crate::layout::players::player;
use crate::layout::trade::*;
use crate::layout::units::{LIST_OWNER, unit};
use crate::port::{Ctx, Mem};

/// The second word of the trade times (`0x496f92`): the period of the count-up.
const PERIOD: u32 = 0x496f92;

fn want(clan: u8, kind: u32) -> u32 {
    WANT_UNITS + clan as u32 * UNIT_ROW + kind * 2
}

fn offer(clan: u8, kind: u32) -> u32 {
    OFFER_UNITS + clan as u32 * UNIT_ROW + kind * 2
}

fn amount(c: &Ctx, clan: u8, kind: u32) -> (u16, u16) {
    (stock(clan as u32, kind).amount(c), stock(clan as u32, kind).theft_floor(c))
}

/// The (kind of entry, kind of unit) of the building's members.
fn kinds(c: &mut Ctx, b: crate::layout::buildings::Building) -> Vec<u8> {
    entries(c, list(b)).into_iter().map(|(_, slot)| unit(c, slot as u32).kind(c)).collect()
}

#[test]
fn a_human_fills_wants_from_its_slot_buildings() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let mine = slot_house(c, HUMAN, 0, 1);
    member(c, mine, 10, 4, 0x1010);
    member(c, mine, 11, 4, 0x1011);
    let theirs = slot_house(c, OTHER, 0, 2);
    c.wr16(want(OTHER, 4), 3);
    fill_wants(c, HUMAN, OTHER);
    assert_eq!(entries(c, list(theirs)), [(1, 10), (1, 11)]);
    assert_eq!((entries(c, list(mine)), c.rd16(want(OTHER, 4))), (vec![], 1));
}

#[test]
fn a_computer_spawns_the_wanted_units_and_full_buildings_get_none() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let theirs = slot_house(c, OTHER, 3, 2);
    c.wr16(want(OTHER, 4), 2);
    fill_wants(c, AI, OTHER);
    assert_eq!((kinds(c, theirs), c.rd16(want(OTHER, 4))), (vec![4, 4], 0));
    for (_, slot) in entries(c, list(theirs)) {
        assert_eq!(unit(c, slot as u32).owner(c), AI);
    }
    // The two spawned units belong to another clan: the building is now full (limit 4 / 2).
    c.wr16(want(OTHER, 4), 1);
    fill_wants(c, AI, OTHER);
    assert_eq!((kinds(c, theirs).len(), c.rd16(want(OTHER, 4))), (2, 1));
    // The next slot takes it.
    let second = slot_house(c, OTHER, 9, 3);
    fill_wants(c, AI, OTHER);
    assert_eq!((kinds(c, second), c.rd16(want(OTHER, 4))), (vec![4], 0));
}

#[test]
fn nobody_without_a_controller_gets_units() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let theirs = slot_house(c, OTHER, 0, 2);
    c.wr16(want(OTHER, 4), 1);
    player(3).set_controller(c, 0);
    fill_wants(c, 3, OTHER);
    assert_eq!((entries(c, list(theirs)), c.rd16(want(OTHER, 4))), (vec![], 1));
}

#[test]
fn wanted_stock_is_paid_by_a_human_and_added_to_the_wanting_clan() {
    for (giver, paid) in [(HUMAN, 0), (AI, 1)] {
        let mut b = barter();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        for clan in [giver, OTHER] {
            for kind in [METAL_SCRAPS, FOOD, STONE] {
                stock(clan as u32, kind).set_amount(c, 100);
                stock(clan as u32, kind).set_theft_floor(c, 40);
            }
        }
        let row = WANT_STOCK + OTHER as u32 * STOCK_ROW;
        c.wr16(row + METAL_SCRAPS * 2, 7);
        c.wr16(row + STONE * 2, 9);
        fill_wants(c, giver, OTHER);
        assert_eq!(amount(c, OTHER, METAL_SCRAPS), (107, 47));
        assert_eq!(amount(c, OTHER, STONE), (109, 49));
        assert_eq!(amount(c, OTHER, FOOD), (100, 40));
        let want = if paid == 0 { (91, 31) } else { (100, 40) };
        assert_eq!(amount(c, giver, STONE), want);
        assert_eq!((c.rd16(row), c.rd16(row + 4)), (0, 0));
    }
}

#[test]
fn finishing_needs_the_other_sides_flag_unless_the_first_is_a_computer() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    stock(OTHER as u32, FOOD).set_amount(c, 10);
    c.wr16(OFFER_STOCK + OTHER as u32 * STOCK_ROW + FOOD * 2, 4);
    finish(c, HUMAN, OTHER);
    assert_eq!((SWAP_FLAG.get(c, 0), amount(c, HUMAN, FOOD).0), (1, 0));
    finish(c, HUMAN, OTHER);
    assert_eq!(SWAP_FLAG.get(c, 0), 0);
    SWAP_FLAG.set(c, 1, 1);
    finish(c, HUMAN, OTHER);
    assert_eq!((SWAP_FLAG.get(c, 0), SWAP_FLAG.get(c, 1), amount(c, HUMAN, FOOD).0), (0, 0, 4));
    // A computer clan settles alone.
    c.wr16(OFFER_STOCK + OTHER as u32 * STOCK_ROW + FOOD * 2, 2);
    finish(c, AI, OTHER);
    assert_eq!((SWAP_FLAG.get(c, AI as u32), amount(c, AI, FOOD).0), (0, 2));
}

/// The queue of the barter of `clan` in the table of buildings.
fn queued_kinds(c: &mut Ctx, clan: u8) -> Vec<(u8, u16)> {
    let at = table_addr(c, 8, clan);
    entries(c, at.address())
}

#[test]
fn a_clan_trading_alone_queues_the_offered_unit_it_lacks() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    SELF_ONLY.set(c, 0, 1);
    PARTNER.set(c, 0, OTHER);
    let mine = slot_house(c, HUMAN, 0, 1);
    c.wr16(offer(HUMAN, 4), 1);
    assert_eq!(settle_unit(c, HUMAN, 4), 1);
    assert_eq!(queued_kinds(c, HUMAN), [(6, 4)]);
    member(c, mine, 10, 4, 0x1010);
    assert_eq!(settle_unit(c, HUMAN, 4), 0);
    assert_eq!((queued_kinds(c, HUMAN).len(), c.rd16(offer(HUMAN, 4))), (1, 1));
    assert_eq!(settle_unit(c, HUMAN, 5), 0, "nothing offered or wanted");
}

#[test]
fn a_clan_trading_alone_gets_its_wanted_unit_from_its_partner() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    SELF_ONLY.set(c, 0, 1);
    PARTNER.set(c, 0, OTHER);
    let theirs = slot_house(c, OTHER, 0, 2);
    c.wr16(want(HUMAN, 4), 1);
    assert_eq!(settle_unit(c, HUMAN, 4), 0);
    assert_eq!((kinds(c, theirs), c.rd16(want(HUMAN, 4))), (vec![4], 0));
    // Without a building of the partner nothing appears, which counts as missing.
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    SELF_ONLY.set(c, 0, 1);
    PARTNER.set(c, 0, OTHER);
    c.wr16(want(HUMAN, 4), 1);
    assert_eq!(settle_unit(c, HUMAN, 4), 1);
    assert_eq!(c.rd16(want(HUMAN, 4)), 0);
}

#[test]
fn a_barter_of_two_queues_what_the_player_lacks_and_spawns_the_partners_offer() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    PARTNER.set(c, 0, OTHER);
    let mine = slot_house(c, HUMAN, 0, 1);
    let theirs = slot_house(c, OTHER, 0, 2);
    c.wr16(want(OTHER, 4), 1);
    assert_eq!(settle_unit(c, HUMAN, 4), 1);
    assert_eq!(queued_kinds(c, HUMAN), [(6, 4)]);
    member(c, mine, 10, 4, 0x1010);
    assert_eq!(settle_unit(c, HUMAN, 4), 0);
    c.wr16(offer(OTHER, 4), 2);
    assert_eq!(settle_unit(c, HUMAN, 4), 0);
    assert_eq!((kinds(c, theirs), c.rd16(offer(OTHER, 4))), (vec![4], 1));
    // Nothing is wanted, so the spawned unit is not found (the count looked for is 0).
    c.wr16(want(OTHER, 4), 0);
    assert_eq!(settle_unit(c, HUMAN, 4), 1);
    assert_eq!(c.rd16(offer(OTHER, 4)), 0);
}

/// Two human clans, three members each in their slot buildings, the second the partner of the first.
fn two_traders(c: &mut Ctx) -> [crate::layout::buildings::Building; 2] {
    PARTNER.set(c, 0, OTHER);
    PARTNER.set(c, 1, HUMAN);
    let mine = slot_house(c, HUMAN, 0, 1);
    let theirs = slot_house(c, OTHER, 0, 2);
    for (i, kind) in [4, 5, 6].into_iter().enumerate() {
        member(c, mine, 10 + i as u16, kind, 0x1010 + i as u16);
        member(c, theirs, 20 + i as u16, kind, 0x2020 + i as u16);
    }
    [mine, theirs]
}

#[test]
fn an_accepted_barter_swaps_members_moves_attitude_and_resets_both() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let [mine, theirs] = two_traders(c);
    TRADE_VALUE.set(c, 55);
    stock(HUMAN as u32, FOOD).set_amount(c, 10);
    c.wr16(OFFER_STOCK + FOOD * 2, 4);
    accept(c, HUMAN);
    // A fifth of the value: the partner likes the player more.
    assert_eq!(crate::diplomacy::attitude(c, OTHER, HUMAN), 11);
    assert_eq!((amount(c, HUMAN, FOOD).0, amount(c, OTHER, FOOD).0), (6, 4));
    // Each took a member of the other and owns it now.
    assert_eq!((unit(c, 11).owner(c), unit(c, 21).owner(c)), (OTHER, HUMAN));
    assert!(entries(c, list(mine)).contains(&(1, 21)));
    assert!(entries(c, list(theirs)).contains(&(1, 11)));
    assert_eq!((PARTNER.get(c, 0), PARTNER.get(c, 1)), (0xff, 0xff));
    assert_eq!(messages(c), [(0x21, 0x25b)]);
}

#[test]
fn a_barter_that_cannot_be_paid_changes_nothing() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let [mine, _] = two_traders(c);
    TRADE_VALUE.set(c, 55);
    // The partner offers food it does not have.
    let offered = OFFER_STOCK + OTHER as u32 * STOCK_ROW + FOOD * 2;
    c.wr16(offered, 4);
    accept(c, HUMAN);
    assert_eq!((entries(c, list(mine)).len(), TRADE_VALUE.get(c), PARTNER.get(c, 0)), (3, 55, OTHER));
    assert_eq!((crate::diplomacy::attitude(c, OTHER, HUMAN), messages(c)), (0, vec![]));
    // Nor when a unit is missing.
    c.wr16(offered, 0);
    c.wr16(want(OTHER, 9), 1);
    accept(c, HUMAN);
    assert_eq!((entries(c, list(mine)).len(), messages(c)), (3, vec![]));
}

#[test]
fn a_clan_trading_alone_acts_for_itself() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let [_, theirs] = two_traders(c);
    SELF_ONLY.set(c, 0, 1);
    LIST_OWNER.set(c, OTHER);
    TRADE_VALUE.set(c, 55);
    accept(c, HUMAN);
    assert_eq!(unit(c, 11).owner(c), OTHER);
    assert!(entries(c, list(theirs)).contains(&(1, 11)));
    assert_eq!(crate::diplomacy::attitude(c, OTHER, HUMAN), 11);
}

/// The player trades with a computer clan that cannot pay, so no barter is accepted.
fn waiting(c: &mut Ctx) {
    PARTNER.set(c, 0, AI);
    PARTNER.set(c, AI as u32, HUMAN);
    SELF_ONLY.set(c, 0, 1);
    FLAG_4E2E7C.set(c, 0, 4);
    c.wr16(PERIOD, 10);
    // The player wants food the partner does not have.
    c.wr16(WANT_STOCK + HUMAN as u32 * STOCK_ROW + FOOD * 2, 4);
}

#[test]
fn a_barter_awaiting_the_partner_counts_up_and_reminds_every_eight_periods() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    waiting(c);
    for (tick, count, said) in [(11, 0, 0), (20, 1, 0), (80, 2, 1), (90, 3, 1)] {
        TICK_COUNTER.set(c, tick);
        tick_step(c, HUMAN);
        assert_eq!((WORD_4E2940.get(c, 0), messages(c).len()), (count, said));
    }
    assert_eq!(messages(c), [(0x21, 0x25a)]);
}

#[test]
fn a_barter_that_runs_out_is_dropped_and_leaves_a_grudge() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    waiting(c);
    // Both clans dislike each other by 5 once (event 0xb).
    let grudge = crate::layout::players::GrudgeEvent::at(0xb);
    grudge.set_threshold(c, 1);
    grudge.set_delta(c, -5);
    TICK_COUNTER.set(c, 1);
    WORD_4E2940.set(c, 0, 0x20);
    tick_step(c, HUMAN);
    assert_eq!((PARTNER.get(c, 0), messages(c)), (AI, vec![]));
    WORD_4E2940.set(c, 0, 0x21);
    tick_step(c, HUMAN);
    assert_eq!((PARTNER.get(c, 0), PARTNER.get(c, AI as u32)), (0xff, 0xff));
    assert_eq!(messages(c), [(0x21, 0x25c)]);
}

#[test]
fn the_asked_clan_steps_its_partners_barter() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    waiting(c);
    TICK_COUNTER.set(c, 10);
    // Clan 2 is not self-only: the barter of clan 0, its partner, counts.
    tick_step(c, AI);
    assert_eq!((WORD_4E2940.get(c, 0), WORD_4E2940.get(c, AI as u32)), (1, 0));
}

#[test]
fn an_accepted_state_five_completes_at_once() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    two_traders(c);
    SELF_ONLY.set(c, 0, 1);
    for state in [0, 3] {
        FLAG_4E2E7C.set(c, 0, state);
        tick_step(c, HUMAN);
        assert_eq!(PARTNER.get(c, 0), OTHER);
    }
    FLAG_4E2E7C.set(c, 0, 5);
    tick_step(c, HUMAN);
    assert_eq!((PARTNER.get(c, 0), messages(c)), (0xff, vec![(0x21, 0x25b)]));
}
