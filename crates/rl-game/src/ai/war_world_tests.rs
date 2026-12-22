//! More tests of [`super::war`], [`super::war_steps`] and the whole-clan part of
//! [`super::squads`], in a world with a map and buildings.

use super::clan_tick;
use super::squads::{self, disband, join_kind_squad, reset_all};
use super::steps::NO;
use super::test_world::{CLAN, NULL_SQUAD};
use super::war;
use super::war_steps::{building_in_zone, fill_with_soldiers, find_waypoint};
use crate::buildings::test_world::*;
use crate::layout::ai::*;
use crate::layout::map::{FOG_MAPS, PLANE_PTRS};
use crate::layout::units::{KIND_PAIR_FLAGS, unit};
use crate::objectives::CLAN_COUNT_A;
use crate::port::{Ctx, Mem};

/// The planner's period (it divides by it).
const PLAN_PERIOD: u32 = 0x52_1364;

#[test]
fn enemy_buildings_count_at_their_centre() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    AI_BUILDING_VALUES.set(c, 0xc, 30);
    AI_BUILDING_VALUES.set(c, 9, 7);
    // One of the enemy, one of the clan's own.
    house(c, 7, OTHER, 0xc, 0x1414);
    stand(c, 7, 0x1414);
    house(c, 8, AI, 0xc, 0x1416);
    stand(c, 8, 0x1416);
    assert_eq!(war::enemy_strength(c, AI as u32, 0x1414, 4), 30);
    assert_eq!(war::enemy_strength(c, AI as u32, 0x2020, 2), 0);
    assert_eq!(war::enemy_building(c, AI as u32, 0x1414, 4), NONE as u32, "type 0xc is no danger");
    house(c, 9, OTHER, 0xa, 0x1818);
    stand(c, 9, 0x1818);
    assert_eq!(war::enemy_building(c, AI as u32, 0x1818, 1), 9);
    assert_eq!(war::enemy_building(c, OTHER as u32, 0x1818, 1), NONE as u32);
}

#[test]
fn a_building_in_the_zone_that_is_not_the_clans_is_found() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    house(c, 7, AI, 0xc, 0x2021);
    stand(c, 7, 0x2021);
    house(c, 8, OTHER, 0xc, 0x2222);
    stand(c, 8, 0x2222);
    let find = |c: &mut Ctx, r| script(c, building_in_zone, &[0x2020, r]);
    assert_eq!(find(c, 1), NO, "its own, and the other is further");
    assert_eq!(find(c, 2), 8);
}

#[test]
fn a_waypoint_is_the_first_good_tile_from_the_far_end() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    const MAP: u32 = 0x6d_0000;
    const FOG: u32 = 0x6e_0000;
    PLANE_PTRS.set(c, 1, MAP);
    FOG_MAPS.set(c, 1, FOG);
    let way = |c: &mut Ctx| script(c, find_waypoint, &[0x2010, 0x2014, 1]);
    // On the map and seen: none is good, the answer is halfway, in the row the two share.
    assert_eq!(way(c), 0x12);
    // In the fog a tile of the clan's map on the same ground is good.
    c.wr8(FOG + 0x2013, 0x10);
    assert_eq!(way(c), 0x2013);
    // Off the clan's map a tile without a building is good.
    c.wr8(MAP + 0x2014, 0x10);
    assert_eq!(way(c), 0x2014);
    house(c, 7, OTHER, 0xc, 0x2014);
    stand(c, 7, 0x2014);
    assert_eq!(way(c), 0x2013);
}

#[test]
fn filling_a_squad_without_both_squads_or_a_taker_does_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    put(c, 1, AI, 0, 0x1010);
    let from = squad(c, 1, &[1]);
    let to = squad(c, 1, &[]);
    Squad::at(to).set_w14(c, 10);
    let fill = |c: &mut Ctx, from, to| script(c, fill_with_soldiers, &[from, to, 100, 0x1010]);
    assert_eq!((fill(c, NULL_SQUAD, to), fill(c, from, NULL_SQUAD)), (0, 0));
    // A squad of a kind that takes no one of type 0.
    AI_UNIT_VALUES.set(c, 0, 5);
    assert_eq!(fill(c, from, to), 0);
    assert_eq!((members(c, from), members(c, to)), (vec![1], vec![]));
}

/// The clan trains unit type 1 (list 0x498cec, count word 0xd) in buildings of type 1.
fn can_train(ctx: &mut Ctx) {
    for (at, list) in [(0x498cec, &[1, 0xd, 0xff][..]), (0x498ce0, &[0xff]), (0x498cd8, &[0xff])] {
        ctx.wr_bytes(at, list);
    }
    ctx.wr8(KIND_PAIR_FLAGS + 26 * CLAN + 1, 1);
    AiClan::at(CLAN).set_words(ctx, 0xd, 1);
    AI_UNIT_VALUES.set(ctx, 1, 8);
    SCRIPT_ENTRIES.set(ctx, 3, 1);
}

#[test]
fn an_order_puts_a_new_worker_in_the_training_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    can_train(c);
    let busy = squad(c, 10, &[]);
    let h = house(c, 7, AI, 1, 0x2020);
    assert_eq!(war::order_units(c, CLAN, 8), 1);
    let &[slot] = &members(c, busy)[..] else { panic!("{:?}", members(c, busy)) };
    let w = unit(c, slot as u32);
    assert_eq!((w.kind(c), w.owner(c), w.state(c)), (9, AI, 0xe));
    assert_eq!(entries(c, list(h)), [(1, slot)]);
    assert_eq!(take_tasks(c, CLAN), [(3, [1, 0, 0])]);
}

#[test]
fn without_a_usable_building_only_the_task_is_started() {
    for case in 0..3 {
        let mut b = town();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        can_train(c);
        let busy = squad(c, 10, &[]);
        if case > 0 {
            let h = house(c, 7, AI, 1, 0x2020);
            match case {
                1 => h.set_state(c, 3),
                _ => crate::groups::reset(c, list(h), 0),
            }
        }
        assert_eq!(war::order_units(c, CLAN, 8), 1, "case {case}");
        assert_eq!(members(c, busy), [], "case {case}");
        assert_eq!(take_tasks(c, CLAN), [(3, [1, 0, 0])], "case {case}");
    }
}

#[test]
fn a_squad_without_a_record_waits_for_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let task = queue(c, 0x30, 0);
    war::set_wait(c, CLAN, task, NULL_SQUAD, 7);
    assert_eq!(Task::at(task).b5e(c), 0);
}

#[test]
fn disbanding_gathers_the_units_in_the_first_squad() {
    for keeper in [true, false] {
        let mut b = town();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        put(c, 1, AI, 0, 0x1010);
        put(c, 2, AI, 0, 0x1111);
        put(c, 3, AI, 0, 0x1212);
        let home = if keeper { squad(c, 0, &[]) } else { NULL_SQUAD };
        let attack = squad(c, 3, &[1, 2]);
        let last = squad(c, 19, &[3]);
        disband(c, CLAN);
        assert_eq!([attack, last].map(|s| Squad::at(s).used(c)), [0, 0]);
        assert_eq!([3, 19].map(|k| squads::head(c, CLAN, k)), [-1, -1]);
        if keeper {
            assert_eq!(members(c, home), [3, 2, 1]);
        }
    }
}

#[test]
fn a_unit_joins_the_squad_that_waits_for_its_type() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    put(c, 1, AI, 5, 0x1010);
    let fallback = squad(c, 0, &[]);
    let other = squad(c, 20, &[]);
    let wants = squad(c, 20, &[]);
    Squad::at(other).set_b1a(c, 4);
    Squad::at(wants).set_b1a(c, 5);
    let task = queue(c, 0x30, 0);
    Squad::at(wants).set_d8(c, task as i32);
    // Put the wanting squad second in the line.
    assert_eq!(squads::head(c, CLAN, 20), wants as i32);
    crate::layout::ai::SQUAD_HEADS.set(c, CLAN * 24 + 20, other as i32);
    Squad::at(other).set_d4(c, wants as i32);
    Squad::at(wants).set_d4(c, -1);
    assert_eq!(join_kind_squad(c, 1, fallback), squads::JOINED_KIND_SQUAD);
    assert_eq!((members(c, wants), members(c, fallback)), (vec![1], vec![]));
    assert_eq!((woken(c, task), Squad::at(wants).b1a(c)), (Some(1), 0xff));
    assert_eq!((squads::head(c, CLAN, 20), Squad::at(other).d4(c)), (other as i32, -1));
}

#[test]
fn a_reset_gives_each_computer_clan_a_squad_of_its_units() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    put(c, 1, AI, 0, 0x1010);
    put(c, 2, HUMAN, 0, 0x1111);
    put(c, 3, AI, 0, 0x1212);
    put(c, 4, AI, 0, 0x1313).set_state(c, 0);
    squad(c, 3, &[]);
    assert_eq!(reset_all(c), 0);
    let home = squads::head(c, CLAN, 0);
    assert_eq!(members(c, home as u32), [3, 1]);
    assert_eq!(squads::head(c, CLAN, 3), -1);
    assert_eq!(squads::head(c, HUMAN as u32, 0), -1);
}

#[test]
fn a_type_with_an_empty_counter_cannot_be_ordered() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    can_train(c);
    AiClan::at(CLAN).set_words(c, 0xd, 0);
    assert_eq!(war::order_units(c, CLAN, 8), 0xff);
    assert_eq!(take_tasks(c, CLAN), []);
}

#[test]
fn with_every_unit_slot_taken_no_worker_is_made() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    can_train(c);
    let busy = squad(c, 10, &[]);
    let h = house(c, 7, AI, 1, 0x2020);
    for slot in 0..800 {
        unit(c, slot).set_state(c, 7);
    }
    assert_eq!(war::order_units(c, CLAN, 8), 1);
    assert_eq!((members(c, busy), entries(c, list(h))), (vec![], vec![]));
}

#[test]
fn a_squad_number_without_a_record_takes_no_soldiers() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    put(c, 1, AI, 0, 0x1010);
    let from = squad(c, 1, &[1]);
    // What a record at address 0 would read as: room for ten.
    Squad::from_addr(0).set_w14(c, 10);
    AI_UNIT_VALUES.set(c, 0, 5);
    UNIT_TYPE_MASKS.set(c, 0, u16::MAX.into());
    assert_eq!(script(c, fill_with_soldiers, &[from, NULL_SQUAD, 100, 0x1010]), 0);
    assert_eq!(members(c, from), [1]);
}

#[test]
fn a_clan_with_no_units_for_ten_ticks_is_eliminated() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let st = crate::layout::players::ClanState::at(3);
    // The period of the build queue (it divides by it).
    AiClan::at(3).set_phase_value(c, 1000);
    // And the interval of the economy step.
    c.wr32(crate::ai::economy::ECON + 3 * 0xa8 + 0x40, 1000);
    c.wr32(PLAN_PERIOD, 1000);
    // The clan's own planning period, the first word of its record.
    c.wr32(crate::layout::ai::AiClanC::at(3).addr, 1000);
    crate::layout::TICK_COUNTER.set(c, 1);
    for _ in 0..9 {
        clan_tick(c, 3);
    }
    assert_eq!((st.idle_ticks(c), st.eliminated(c)), (9, 0));
    // A unit of either count starts the streak again.
    CLAN_COUNT_A.set(c, 3, 1);
    clan_tick(c, 3);
    assert_eq!(st.idle_ticks(c), 0);
    CLAN_COUNT_A.set(c, 3, 0);
    for _ in 0..10 {
        clan_tick(c, 3);
    }
    assert_eq!((st.idle_ticks(c), st.eliminated(c)), (10, 1));
    clan_tick(c, 3);
    assert_eq!(st.idle_ticks(c), 10, "nothing more happens");
}
