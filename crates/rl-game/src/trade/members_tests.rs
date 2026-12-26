//! The moves of units in and out of the slot buildings (`trade.rs`) and the countdown.

use super::barter_world::*;
use super::{
    countdown, find_slot_member, hand_over_offered_units, release_slot_members, remove_from_slots, reset_partner,
};
use crate::groups;
use crate::groups::List;
use crate::layout::TICK_COUNTER;
use crate::layout::messages::MSG_WRITE;
use crate::layout::trade::*;
use crate::layout::units::unit;
use crate::port::{Ctx, Mem};

#[test]
fn a_computer_sends_the_members_after_the_first_away() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let a = slot_house(c, AI, 0, 1);
    let other = slot_house(c, AI, 4, 2);
    // Type 9 first in both: the first one met stays for good.
    member(c, a, 10, 9, 0x1010);
    member(c, a, 11, 4, 0x1011);
    member(c, other, 20, 9, 0x2020);
    member(c, other, 21, 5, 0x2021);
    release_slot_members(c, AI as u32);
    assert_eq!((unit(c, 10).state(c), unit(c, 11).state(c)), (7, 0));
    assert_eq!(unit(c, 21).state(c), 0);
    assert_eq!(entries(c, list(a)), [(1, 10)]);
}

#[test]
fn only_one_building_keeps_its_type_nine() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let a = slot_house(c, AI, 0, 1);
    let other = slot_house(c, AI, 4, 2);
    member(c, a, 10, 9, 0x1010);
    member(c, other, 20, 9, 0x2020);
    release_slot_members(c, AI as u32);
    assert_eq!((entries(c, list(a)).len(), entries(c, list(other)).len()), (1, 0));
}

#[test]
fn a_human_clan_keeps_its_members() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let a = slot_house(c, HUMAN, 0, 1);
    member(c, a, 10, 4, 0x1010);
    member(c, a, 11, 4, 0x1011);
    release_slot_members(c, HUMAN as u32);
    assert_eq!((entries(c, list(a)).len(), unit(c, 11).state(c)), (2, 7));
}

#[test]
fn a_member_is_found_by_type_in_slot_then_list_order() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let second = slot_house(c, HUMAN, 7, 2);
    let first = slot_house(c, HUMAN, 2, 1);
    member(c, second, 20, 5, 0x2020);
    member(c, first, 10, 4, 0x1010);
    member(c, first, 11, 5, 0x1011);
    member(c, first, 12, 5, 0x1012);
    let out = SCRATCH;
    assert_eq!(find_slot_member(c, HUMAN, 5, out) as u16, 11);
    assert_eq!(c.rd16(out), 1);
    assert_eq!(find_slot_member(c, HUMAN, 6, out), 0xffff);
    assert_eq!(c.rd16(out), 1, "nothing written");
    assert_eq!(find_slot_member(c, OTHER, 5, out), 0xffff);
}

#[test]
fn removing_a_unit_takes_it_off_every_slot_building_of_the_owner() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let a = slot_house(c, OTHER, 0, 1);
    let second = slot_house(c, OTHER, 3, 2);
    let mine = slot_house(c, HUMAN, 0, 3);
    for (kind, value) in [(6, 10), (1, 10), (1, 12), (1, 10), (1, 10)] {
        groups::add(c, List::from_address(list(a)), kind, value);
    }
    groups::add(c, List::from_address(list(second)), 1, 10);
    groups::add(c, List::from_address(list(mine)), 1, 10);
    remove_from_slots(c, 1, 10);
    // The entry moved into a removed one's place is skipped.
    assert_eq!(entries(c, list(a)), [(6, 10), (1, 12), (1, 10)]);
    assert_eq!(entries(c, list(second)), []);
    assert_eq!(entries(c, list(mine)), [(1, 10)]);
}

#[test]
fn the_offered_units_go_to_nobody_from_the_first_slot_building() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let a = slot_house(c, HUMAN, 1, 1);
    let second = slot_house(c, HUMAN, 2, 2);
    member(c, a, 10, 4, 0x1010);
    member(c, a, 11, 5, 0x1011);
    member(c, a, 12, 4, 0x1012);
    member(c, second, 20, 4, 0x2020);
    // A guest of another clan in the building is not handed over.
    put(c, 30, OTHER, 4, 0x3030);
    groups::add(c, List::from_address(list(a)), 1, 30);
    c.wr16(OFFER_UNITS + 4 * 2, 4);
    hand_over_offered_units(c, HUMAN);
    let owners = [10, 11, 12, 20, 30].map(|u| unit(c, u).owner(c));
    assert_eq!(owners, [200, HUMAN, 200, HUMAN, OTHER]);
    assert_eq!(c.rd16(OFFER_UNITS + 4 * 2), 2, "only two found");
}

#[test]
fn a_reset_of_the_partner_resets_both_slots() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    PARTNER.set(c, 1, 3);
    PARTNER.set(c, 3, 1);
    PARTNER.set(c, 2, 0);
    reset_partner(c, 1);
    assert_eq!([1, 3, 2].map(|k| PARTNER.get(c, k)), [0xff, 0xff, 0]);
}

/// The countdown of a barter of clan 0 with clan 1, that waits (state 3) with the offer closed.
fn waiting(c: &mut Ctx) {
    SELF_ONLY.set(c, 0, 1);
    PARTNER.set(c, 0, 1);
    FLAG_4E2E7C.set(c, 0, 3);
    TIMES.set(c, 4);
}

#[test]
fn an_open_barter_counts_up_every_period_and_is_valued() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    waiting(c);
    OPEN.set(c, 0, 1);
    UNIT_PRICE.set(c, 2, 10);
    c.wr16(OFFER_UNITS + 4, 1);
    for (tick, count) in [(3, 0), (4, 1), (7, 1), (8, 2)] {
        TICK_COUNTER.set(c, tick);
        countdown(c, HUMAN);
        assert_eq!(WORD_4E2938.get(c, 0), count);
    }
    // Offered for nothing: the best ratio.
    assert_eq!(RATIO.get(c, 0), 0xc8);
    // The other clan of the barter counts for its partner.
    SELF_ONLY.set(c, 1, 0);
    PARTNER.set(c, 1, 0);
    TICK_COUNTER.set(c, 12);
    countdown(c, OTHER);
    assert_eq!(WORD_4E2938.get(c, 0), 3);
    assert_eq!(MSG_WRITE.get(c), 0);
}

#[test]
fn a_bad_ratio_at_the_end_of_the_countdown_drops_the_barter() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    waiting(c);
    WORD_4E2938.set(c, 0, 0x11);
    RATIO.set(c, 0, 99);
    countdown(c, HUMAN);
    assert_eq!((PARTNER.get(c, 0), FLAG_4E2E7C.get(c, 0)), (0xff, 0));
    assert_eq!(messages(c), [(0x21, 0x259)]);
}

#[test]
fn a_good_ratio_at_the_end_of_the_countdown_is_announced() {
    let mut b = barter();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    waiting(c);
    WORD_4E2938.set(c, 0, 0x11);
    RATIO.set(c, 0, 100);
    countdown(c, HUMAN);
    assert_eq!(messages(c), [(0x21, 0x25a)]);
}
