//! Tests of the orders given to a building ([`super::orders`]) and of what they are paid with
//! ([`super::upkeep`]).

use super::orders::*;
use super::test_world::*;
use super::upkeep::*;
use crate::groups::List;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::*;
use crate::layout::economy::{Storage, stock};
use crate::layout::sections::IniSection;
use crate::layout::trade::FLAG_4E2E7C;
use crate::layout::units::{UnitStats, unit};
use crate::port::{Ctx, Mem};

const HOUSE: u16 = 3;
const AT: u16 = 0x0a0a;

/// Unit type `kind` costs `(food, stone, metal)`.
fn cost(ctx: &mut Ctx, kind: u8, (food, stone, metal): (u16, u16, u16)) {
    let s = UnitStats::at(kind as u32);
    s.set_cost_potato(ctx, food);
    s.set_cost_rock(ctx, stone);
    s.set_cost_piece(ctx, metal);
}

fn floor(ctx: &mut Ctx, clan: u8) {
    for kind in 0..3 {
        stock(clan as u32, kind).set_theft_floor(ctx, 0);
    }
}

#[test]
fn training_nine_takes_the_first_unit_that_is_not_nine_or_follows_one() {
    for (kinds, want) in [(vec![1, 9], 1), (vec![9, 9], 2), (vec![9, 5], 2), (vec![9], 0)] {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, HOUSE, HUMAN, 1, AT);
        // A unit of type 9 makes the list count for this building type.
        for (i, &k) in (1..).zip(&kinds) {
            member(ctx, h, i, k, AT);
        }
        if !kinds.contains(&9) {
            member(ctx, h, 8, 9, AT);
        }
        start_training_nine(ctx, HOUSE);
        if want == 0 {
            assert_eq!((h.training_active(ctx), h.target2(ctx)), (0, NONE), "{kinds:?}");
            continue;
        }
        let slot = want as u16;
        assert_eq!((h.state(ctx), h.training_active(ctx), h.target2(ctx)), (4, 1, slot), "{kinds:?}");
        assert_eq!((h.field_7e(ctx), h.field_80(ctx), h.field_82(ctx)), (0x80, 0, 0xffab));
        assert_eq!(h.tag(ctx), kinds[slot as usize - 1]);
        let u = unit(ctx, slot as u32);
        assert_eq!((u.facing_want(ctx), u.facing(ctx)), (0xd, 0xd));
    }
}

#[test]
fn training_nine_needs_units_a_free_clan_and_no_target() {
    let start = |nine: bool, flag: u8, target: u16| {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, HOUSE, OTHER, 1, AT);
        member(ctx, h, 1, if nine { 9 } else { 0 }, AT);
        member(ctx, h, 2, 9, AT);
        if !nine {
            h.set_kind(ctx, 0x15);
            crate::groups::reset(ctx, List::from_address(list(h)), 8);
        }
        FLAG_4E2E7C.set(ctx, OTHER as u32, flag);
        h.set_target2(ctx, target);
        start_training_nine(ctx, HOUSE);
        h.training_active(ctx)
    };
    assert_eq!(start(true, 0, NONE), 1);
    assert_eq!(start(true, 0, 0), 1);
    assert_eq!(start(true, 0, 5), 0);
    assert_eq!(start(true, 1, NONE), 0);
    assert_eq!(start(false, 0, NONE), 0);
}

#[test]
fn training_takes_the_unit_while_there_is_room_and_nothing_else_going_on() {
    let start = |members: u16, active: u8, target: u16| {
        let mut b = town();
        let ctx = &mut b.ctx();
        TYPE_8_LIMIT.set(ctx, 4);
        let h = house(ctx, HOUSE, HUMAN, 8, AT);
        for i in 0..members {
            member(ctx, h, 2 + i, 1, AT);
        }
        put(ctx, 1, HUMAN, 5, AT);
        h.set_training_active(ctx, active);
        h.set_target2(ctx, target);
        h.set_state(ctx, 5);
        h.set_field_7e(ctx, 7);
        h.set_field_80(ctx, 8);
        h.set_field_82(ctx, 9);
        let r = start_training(ctx, HOUSE, 1);
        let done = (h.state(ctx), h.training_active(ctx), h.target2(ctx), h.tag(ctx));
        let cleared = (h.field_7e(ctx), h.field_80(ctx), h.field_82(ctx));
        (r, done, cleared)
    };
    // Room for half of 4 plus one.
    let (r, done, cleared) = start(2, 0, NONE);
    assert_eq!((r & 0xff, done, cleared), (1, (4, 1, 1, 5), (0, 0, 0)));
    assert_eq!(start(2, 0, 0).0 & 0xff, 1);
    assert_eq!(start(3, 0, NONE).0, 0);
    assert_eq!(start(2, 1, NONE).0, 0);
    let (r, done, cleared) = start(2, 0, 0x1234);
    assert_eq!((r, done.0, cleared), (0x1200, 5, (7, 8, 9)));
}

#[test]
fn building_a_unit_starts_from_its_health() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, HOUSE, OTHER, 8, AT);
    h.set_field_7e(ctx, 7);
    h.set_field_80(ctx, 8);
    h.set_field_82(ctx, 9);
    let u = put(ctx, 1, OTHER, 5, AT);
    u.set_health(ctx, 60);
    cost(ctx, 5, (21, 0, 0));
    assert_eq!(start_building_unit(ctx, HOUSE, 1), 1);
    assert_eq!((h.state(ctx), h.queue(ctx), h.training_active(ctx)), (4, 1, 1));
    assert_eq!((h.field_7e(ctx), h.field_80(ctx), h.field_82(ctx)), (0, 0, 0));
    assert_eq!((h.tag(ctx), h.target2(ctx), h.training_progress(ctx)), (5, 1, 6000));
    // Half of 21 is 10, times 6000 over 10000.
    assert_eq!(PAID_WORDS.get(ctx, OTHER as u32), 6);
}

#[test]
fn a_site_pays_every_period_until_it_has_the_amount() {
    let site = |count: u32, tick: u32, food: u16| {
        let mut b = town();
        let ctx = &mut b.ctx();
        let h = house(ctx, HOUSE, OTHER, 8, AT);
        h.set_field_104(ctx, 1);
        h.set_amount(ctx, count);
        BUILD_UNIT.set(ctx, 10);
        NOVA_FRAMES.set(ctx, 5);
        NOVA_COSTS.set(ctx, 0, 30);
        NOVA_COSTS.set(ctx, 1, 40);
        TICK_COUNTER.set(ctx, tick);
        stock_up(ctx, OTHER, food, 100, 0);
        floor(ctx, OTHER);
        construction_step(ctx, HOUSE);
        (h.field_104(ctx), h.amount(ctx), stocks(ctx, OTHER), Storage::at(OTHER as u32).fill(ctx))
    };
    // 70 food and 60 stone left of a 1000 capacity: 0 sevenths.
    assert_eq!(site(3, 10, 100), (1, 4, (70, 60, 0), 0));
    assert_eq!(site(3, 11, 100), (1, 3, (100, 100, 0), 0));
    assert_eq!(site(3, 10, 29), (1, 3, (29, 100, 0), 0));
    assert_eq!(site(9, 10, 100).1, 10);
    assert_eq!(site(10, 11, 100), (2, 10, (100, 100, 0), 0));
    assert_eq!(site(11, 10, 100).0, 2);
    // The fill follows the payments: 570 food + 60 stone over 1000 is 4.4 sevenths.
    assert_eq!(site(3, 10, 600).3, 4);
}

#[test]
fn a_finished_site_is_queued_once() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, HOUSE, OTHER, 8, AT);
    h.set_field_104(ctx, 2);
    h.set_field_7e(ctx, 5);
    h.set_level(ctx, 4);
    construction_step(ctx, HOUSE);
    assert_eq!((h.queue(ctx), h.field_7e(ctx), h.field_104(ctx), h.level(ctx)), (1, 0, 3, 0));
    h.set_field_104(ctx, 2);
    h.set_field_7e(ctx, 5);
    construction_step(ctx, HOUSE);
    assert_eq!((h.field_7e(ctx), h.field_104(ctx)), (5, 2));
    h.set_field_104(ctx, 3);
    h.set_queue(ctx, 0);
    construction_step(ctx, HOUSE);
    assert_eq!((h.field_7e(ctx), h.queue(ctx)), (5, 0));
}

/// The flags, the stock, the free tile and the work words after an order.
type Ordered = ((u8, u8, u8, u8), (u16, u16, u16), u16, (u16, u16, u16));

/// Orders a unit of type 5 costing (10, 20, 30) from a building of type `kind`.
fn order(kind: u8, active: u8, stocks_: (u16, u16, u16)) -> Ordered {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, HOUSE, OTHER, kind, AT);
    h.set_state(ctx, 5);
    h.set_queue(ctx, 1);
    h.set_training_active(ctx, active);
    h.set_field_7e(ctx, 7);
    h.set_field_80(ctx, 8);
    h.set_field_82(ctx, 9);
    CLAN_BUILDING.set(ctx, OTHER as u32, HOUSE);
    cost(ctx, 5, (10, 20, 30));
    stock_up(ctx, OTHER, stocks_.0, stocks_.1, stocks_.2);
    floor(ctx, OTHER);
    order_unit(ctx, 5, OTHER);
    let flags = (h.state(ctx), h.training_active(ctx), h.queue(ctx), h.tag(ctx));
    let words = (h.field_7e(ctx), h.field_80(ctx), h.field_82(ctx));
    assert_eq!(h.training_progress(ctx), (flags.3 == 5) as u32);
    (flags, stocks(ctx, OTHER), h.field_7c(ctx), words)
}

#[test]
fn an_order_is_paid_and_starts_the_training() {
    for kind in [1, 2, 5, 0xd, 0xf, 0x10, 0x12] {
        let (flags, left, tile, words) = order(kind, 0, (100, 100, 100));
        assert_eq!((flags, left, words), ((4, 1, 0, 5), (90, 80, 70), (0, 0, 0)), "kind {kind:#x}");
        assert_ne!(tile, 0);
    }
    // Type 0x14 keeps its two words.
    assert_eq!(order(0x14, 0, (100, 100, 100)).3, (0, 8, 9));
}

#[test]
fn an_order_needs_a_training_building_and_all_three_costs() {
    let refused = |r: Ordered, stock: (u16, u16, u16)| {
        assert_eq!((r.0.0, r.0.2, r.1, r.3), (5, 1, stock, (7, 8, 9)));
    };
    refused(order(8, 0, (100, 100, 100)), (100, 100, 100));
    refused(order(1, 1, (100, 100, 100)), (100, 100, 100));
    for short in [(9, 100, 100), (100, 19, 100), (100, 100, 29)] {
        refused(order(1, 0, short), short);
    }
    assert_eq!(order(1, 0, (10, 20, 30)).1, (0, 0, 0));
}

#[test]
fn a_section_is_paid_in_food_and_stone_and_keeps_the_building_busy() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, HOUSE, OTHER, 6, AT);
    h.set_state(ctx, 5);
    CLAN_BUILDING.set(ctx, OTHER as u32, HOUSE);
    let s = IniSection::at(3);
    s.set_cost_patate(ctx, 100);
    s.set_cost_roche(ctx, 200);
    stock_up(ctx, OTHER, 500, 600, 7);
    floor(ctx, OTHER);
    start_section(ctx, OTHER, 3);
    assert_eq!(stocks(ctx, OTHER), (400, 400, 7));
    assert_eq!((h.training_active(ctx), h.state(ctx), h.training_progress(ctx), h.tag(ctx)), (1, 4, 1, 3));
    assert_eq!(Storage::at(OTHER as u32).fill(ctx), 5);
    // Busy: nothing more.
    start_section(ctx, OTHER, 3);
    assert_eq!(stocks(ctx, OTHER), (400, 400, 7));
}

#[test]
fn progress_counts_in_lengths_of_what_is_made() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let h = house(ctx, HOUSE, HUMAN, 1, AT);
    h.set_training_progress(ctx, 1000);
    UnitStats::at(5).set_recruit_time(ctx, 10);
    IniSection::at(5).set_learning(ctx, 20);
    UnitStats::at(7).set_max_health(ctx, 40);
    put(ctx, 1, HUMAN, 7, AT);
    h.set_target2(ctx, 1);
    let mut steps = |kind: u8, queue: u8| {
        h.set_kind(ctx, kind);
        h.set_queue(ctx, queue);
        progress_steps(ctx, HOUSE, 5)
    };
    for kind in [1, 2, 5, 0xd, 0xf, 0x10, 0x14] {
        assert_eq!(steps(kind, 0), 100, "kind {kind:#x}");
    }
    assert_eq!(steps(6, 0), 50);
    assert_eq!(steps(0xe, 0), 25);
    assert_eq!(steps(0x12, 1), 25);
    assert_eq!(steps(0x12, 0), 100);
    assert_eq!(steps(3, 0), 0);
    assert_eq!(progress_steps(ctx, 0xffff, 5), 0);
}

#[test]
fn refresh_all_fills_the_storages_and_rebuilds_the_lists() {
    let mut b = town();
    let ctx = &mut b.ctx();
    let store = house(ctx, 1, OTHER, 3, AT);
    stock_up(ctx, OTHER, 600, 0, 0);
    floor(ctx, OTHER);
    let list = ClanList::BASE + OTHER as u32 * 0x8f0 + 3 * 0x68;
    crate::groups::reset(ctx, List::from_address(list), 1);
    store.set_state(ctx, 0);
    refresh_all(ctx);
    assert_eq!((Storage::at(OTHER as u32).fill(ctx), ctx.rd16(list + 2)), (0, 1));
    store.set_state(ctx, 4);
    refresh_all(ctx);
    assert_eq!((Storage::at(OTHER as u32).fill(ctx), ctx.rd16(list + 2)), (4, 3));
}

#[test]
fn type_4_units_nearby_are_tended_every_period() {
    let tended = |v: u8, tick: u32, at: u16, kind: u8| {
        let mut b = town();
        let ctx = &mut b.ctx();
        house(ctx, HOUSE, HUMAN, 4, AT);
        let u = put(ctx, 1, HUMAN, kind, at);
        let e = crate::layout::players::clan_entry(HUMAN as u32, 4);
        e.set_be(ctx, v);
        TICK_COUNTER.set(ctx, tick);
        assert_eq!(tend_type_4_units(ctx, HOUSE), 0xffff);
        u.byte_da(ctx)
    };
    assert_eq!(tended(0, 0x3c, AT + 4, 4), 1);
    assert_eq!(tended(0, 0x3d, AT, 4), 0);
    // 600 / 10 = 60.
    assert_eq!(tended(10, 120, AT + 0x400, 4), 1);
    assert_eq!(tended(20, 30, AT, 4), 1);
    assert_eq!(tended(20, 31, AT, 4), 0);
    assert_eq!(tended(0, 0x3c, AT + 5, 4), 0);
    assert_eq!(tended(0, 0x3c, AT, 3), 0);
}
