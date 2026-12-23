//! Tests of [`super::steps`]: the script's steps about clans and alliances, units and the costs
//! and stocks it compares. The arithmetic ones are tested next to their code.

use super::steps::*;
use crate::buildings::test_world::*;
use crate::diplomacy::{attitude as liking, set_attitude};
use crate::layout::CAMPAIGN_MISSION;
use crate::layout::ai::*;
use crate::layout::buildings::BuildingType;
use crate::layout::players::{GrudgeEvent, player};
use crate::layout::units::{LIST_OWNER, UnitStats};
use crate::port::{Ctx, Mem};

const ME: u8 = AI;
const REC: AiClan = AiClan::at(super::test_world::CLAN);

/// The guest's byte per pair of clans that [`market_state`] reads.
const PAIR_STATE: u32 = 0x4e_2918;

fn ally(ctx: &mut Ctx, clan: u8, mask: u8) {
    player(ctx, clan as u32).set_ally_mask(ctx, mask);
}

fn masks(ctx: &mut Ctx) -> [u8; 3] {
    [0, 1, 2].map(|c| player(ctx, c).ally_mask(ctx))
}

#[test]
fn the_market_state_of_a_pair_is_read_both_ways() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let state = |c: &mut Ctx, clan| script(c, market_state, &[clan]);
    assert_eq!((state(c, 1), state(c, 3)), (NO, NO));
    c.wr8(PAIR_STATE + 1 + 4 * ME as u32, 1);
    assert_eq!((state(c, 1), state(c, 3)), (YES, NO));
    c.wr8(PAIR_STATE + ME as u32 + 4 * 3, 5);
    assert_eq!(state(c, 3), YES);
}

#[test]
fn a_wait_sleeps_the_running_task() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assert_eq!(script(c, wait, &[30]), YES);
    let t = Task::at(SCRIPT_TASK);
    assert_eq!((t.b5e(c), t.w14(c)), (1, 30));
    assert_eq!(script(c, |c, _| evict_friends(c), &[]), NO);
}

#[test]
fn the_owner_of_a_building_and_the_enemy_at_a_tile() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    house(c, 7, OTHER, 5, 0x1010);
    assert_eq!(script(c, building_owner, &[7]), OTHER as u32);
    assert_eq!(script(c, pick_enemy, &[0x1111]), OTHER as u32);
    assert_eq!(script(c, pick_enemy, &[0x1212]), NO);
}

#[test]
fn an_alliance_is_made_both_ways_with_its_grudge_and_dissolved() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let e = GrudgeEvent::at(0x10);
    e.set_delta(c, 7);
    e.set_threshold(c, 1);
    assert_eq!(script(c, set_alliance, &[1, 1]), YES);
    assert_eq!(masks(c), [0, 1 << ME, 1 << OTHER]);
    assert_eq!((liking(c, ME, OTHER), liking(c, OTHER, ME), liking(c, ME, HUMAN)), (7, 7, 0));
    assert_eq!(script(c, set_alliance, &[1, 0]), YES);
    assert_eq!(masks(c), [0; 3]);
    // Only an alliance of the running clan is dissolved: the other side's stays otherwise.
    ally(c, OTHER, 1 << ME);
    script(c, set_alliance, &[1, 0]);
    assert_eq!(masks(c), [0, 1 << ME, 0]);
}

#[test]
fn a_refused_alliance_is_told_to_the_player_only() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    LIST_OWNER.set(c, HUMAN);
    assert_eq!(script(c, refuse_alliance, &[OTHER as u32]), YES);
    assert_eq!(messages(c), []);
    assert_eq!(script(c, refuse_alliance, &[HUMAN as u32]), YES);
    assert_eq!(script(c, refuse_alliance, &[7]), YES);
    assert_eq!(messages(c), [(0xa, ME as u16 + 0x195)]);
}

#[test]
fn allies_are_counted_without_the_clan_itself() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    ally(c, ME, 0b1001);
    ally(c, OTHER, 0b0100);
    assert_eq!(script(c, ally_count, &[]), 2);
    assert_eq!(script(c, alliance_count, &[OTHER as u32]), 1);
    assert_eq!(script(c, is_allied, &[3]), YES);
    assert_eq!(script(c, is_allied, &[1]), NO);
}

#[test]
fn war_is_declared_from_both_sides() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assert_eq!(script(c, declare_war, &[HUMAN as u32]), YES);
    assert_eq!((liking(c, ME, HUMAN), liking(c, HUMAN, ME), liking(c, ME, OTHER)), (-50, -50, 0));
    assert_eq!(script(c, attitude, &[HUMAN as u32]), -50i32 as u32);
}

#[test]
fn the_most_and_least_liked_clans_skip_the_clan_itself() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let best = |c: &mut Ctx| script(c, |c, a| best_liked_clan(c, a, 9), &[]);
    let worst = |c: &mut Ctx| script(c, |c, a| least_liked_clan(c, a, 9), &[]);
    // Of equals: the last for the most liked, the first for the least.
    assert_eq!((best(c), worst(c)), (3, 0));
    for (clan, v) in [(0, 5), (1, -3), (2, 50), (3, -8)] {
        set_attitude(c, ME, clan, v);
    }
    assert_eq!((best(c), worst(c)), (0, 3));
}

#[test]
fn the_best_liked_clan_that_is_no_ally_is_found() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let find = |c: &mut Ctx| script(c, find_unallied_clan, &[]);
    assert_eq!(find(c), 0, "the first of equals");
    set_attitude(c, ME, 1, 4);
    set_attitude(c, ME, 2, 20);
    assert_eq!(find(c), 1);
    ally(c, ME, 1 << 1);
    assert_eq!(find(c), 0);
    for clan in [0, 3] {
        set_attitude(c, ME, clan, -50);
    }
    assert_eq!(find(c), NO, "none above -50");
}

#[test]
fn in_a_skirmish_no_friend_is_looked_for_among_those_who_are_out() {
    use crate::layout::{CAMPAIGN_MISSION, players::ClanState};
    for (mission, best, friend) in [(5, 3, 0), (crate::skirmish::MISSION, 1, 1)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        CAMPAIGN_MISSION.set(c, mission);
        for clan in [0, 3] {
            ClanState::at(clan).set_eliminated(c, 1);
        }
        assert_eq!(script(c, |c, a| best_liked_clan(c, a, 9), &[]), best);
        assert_eq!(script(c, find_unallied_clan, &[]), friend);
    }
}

#[test]
fn a_unit_is_typed_and_moved() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = put(c, 5, AI, 7, 0x1010);
    assert_eq!(script(c, unit_type, &[5]), 7);
    assert_eq!(script(c, move_unit, &[0x2020, 5]), YES);
    assert_eq!((u.state(c), u.tile_7e(c)), (2, 0x2020));
    u.set_state(c, 4);
    script(c, move_unit, &[0x3030, 5]);
    assert_eq!((u.state(c), u.tile_7e(c)), (4, 0x2020));
}

#[test]
fn costs_of_units_and_buildings_by_resource_number() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = UnitStats::at(3);
    s.set_cost_potato(c, 7);
    s.set_cost_piece(c, 11);
    s.set_cost_rock(c, 13);
    assert_eq!([0, 1, 2].map(|i| script(c, unit_cost, &[i, 3])), [7, 13, 11]);
    let t = BuildingType::at(5);
    t.set_field_08(c, 21);
    t.set_field_0a(c, 22);
    t.set_field_0c(c, 23);
    assert_eq!([0, 1, 2].map(|i| script(c, building_cost, &[i, 5])), [21, 22, 23]);
    CAMPAIGN_MISSION.set(c, 6);
    assert_eq!(script(c, |c, _| mission_number(c), &[]), 6);
}

#[test]
fn stock_is_compared_with_the_amount_asked_for() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    stock_up(c, ME, 10, 20, 30);
    let has = |c: &mut Ctx, kind, n: i32| script(c, has_resource, &[kind, n as u32]);
    for (kind, have) in [(0, 10), (1, 20), (2, 30), (3, 0)] {
        assert_eq!((has(c, kind, have), has(c, kind, have + 1)), (YES, NO), "kind {kind}");
    }
    assert_eq!(has(c, 0, -5), YES, "signed");
}

#[test]
fn a_task_waits_for_a_building_event_of_a_kind() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let other = queue(c, 0x30, 0);
    assert_eq!(script(c, wait_building_message, &[7, 4]), YES);
    let t = Task::at(SCRIPT_TASK);
    assert_eq!((t.wanted_kind(c), t.wanted(c), t.b5e(c)), (4, 7, 1));
    assert_eq!(REC.waiting(c), SCRIPT_TASK as i32);
    assert_eq!(script(c, wait_building_finished, &[9]), YES);
    assert_eq!((t.wanted_kind(c), t.wanted(c)), (2, 9));
    assert_eq!(Task::at(other).b5e(c), 0);
}

#[test]
fn a_building_under_way_is_given_up_with_its_waits() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    REC.set_waiting(c, -1);
    script(c, building_started, &[5]);
    let all = wait_in_line(c, &[(2, 5), (2, 6)]);
    REC.set_waiting(c, all[0] as i32);
    assert_eq!(script(c, building_aborted, &[5]), YES);
    assert_eq!(script(c, building_under_way, &[5]), NO);
    assert_eq!((woken(c, all[0]), woken(c, all[1])), (Some(-1), None));
}

#[test]
fn the_most_liked_clan_is_found_among_disliked_ones() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for (clan, v) in [(0, -20), (1, -5), (3, -30)] {
        set_attitude(c, ME, clan, v);
    }
    assert_eq!(script(c, |c, a| best_liked_clan(c, a, 9), &[]), 1);
}
