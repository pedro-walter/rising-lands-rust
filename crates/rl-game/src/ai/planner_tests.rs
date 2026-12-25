//! Tests of [`super::planner`]: what a computer clan trains and whom it attacks, the order of a
//! zone's targets, what the events of a unit do to its squad, and the start of a mission.

use super::planner::*;
use super::squads;
use super::test_world::*;
use crate::diplomacy::set_attitude;
use crate::layout::ai::*;
use crate::layout::buildings::Building;
use crate::layout::economy::{FOOD, stock};
use crate::layout::players::*;
use crate::layout::research::{ITEM_COUNTS, ResearchState};
use crate::layout::units::*;
use crate::layout::{CAMPAIGN_MISSION, TICK_COUNTER};
use crate::port::{Ctx, Mem};

const REC: AiClanC = AiClanC::at(CLAN);
const STATE: ClanState = ClanState::at(CLAN);
const NO_KEYS: [u32; 3] = [0; 3];

// The periodic task.

/// The tick of the clan's turn: half a period, for clan 2 of 4.
const TURN: u32 = 500;

/// A planner that has only its periodic task to do.
fn waiting(ctx: &mut Ctx) {
    AI_TASK_PERIOD.set(ctx, 1000);
    REC.set_d0(ctx, 100);
    TICK_COUNTER.set(ctx, TURN);
}

fn planned(ctx: &mut Ctx) -> Vec<(u16, [u32; 3])> {
    assert_eq!(plan(ctx, CLAN as i32), 0);
    take_tasks(ctx, CLAN)
}

#[test]
fn each_period_starts_one_of_two_tasks() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    waiting(c);
    next_draws(c, [3], |d| d[0] == 1);
    assert_eq!(planned(c), [(0x27, NO_KEYS)]);
    // The other one needs a building of type 0x10.
    next_draws(c, [3], |d| d[0] == 0);
    assert_eq!(planned(c), []);
    AiClan::at(CLAN).set_words(c, 0x10, 1);
    next_draws(c, [3], |d| d[0] == 0);
    assert_eq!(planned(c), [(0x2a, NO_KEYS)]);
    // Neither is started twice.
    for (draw, kind) in [(1, 0x27), (0, 0x2a)] {
        next_draws(c, [3], |d| d[0] == draw);
        queue(c, kind, 0);
        assert_eq!(planned(c), [(kind, NO_KEYS)]);
    }
}

#[test]
fn the_clans_take_turns_over_the_period() {
    for (clan, turn) in [(0, 0), (1, 250), (2, 500), (3, 750)] {
        for tick in [0, 250, 500, 750] {
            let mut b = ai_world();
            let mut ctx = b.ctx();
            let c = &mut ctx;
            waiting(c);
            AiClanC::at(clan).set_d0(c, 100);
            TICK_COUNTER.set(c, 3000 + tick);
            next_draws(c, [3], |d| d[0] == 1);
            plan(c, clan as i32);
            assert_eq!(queued(c, clan).len(), (tick == turn) as usize, "clan {clan} at {tick}");
        }
    }
}

#[test]
fn the_monsters_have_no_periodic_task() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    waiting(c);
    AiClanC::at(4).set_d0(c, 100);
    TICK_COUNTER.set(c, 1000);
    next_draws(c, [3], |d| d[0] == 1);
    assert_eq!(plan(c, 4), 0);
    assert_eq!(queued(c, 4), []);
}

// The plan of war.

/// A type worth 10 whose enemies count, and one worth 30 whose do not.
const SOLDIER: u8 = 1;
const PEASANT: u8 = 5;
const WAR: u16 = 0x24;
const RAID: u16 = 0x25;

/// A clan on its beat with nothing to train, that likes clan 1 ([`OTHER`]) least; it attacks with
/// a strength above 40, or above 20 at level 3, raids an enemy below 30, and needs an enemy with
/// 100 in stock otherwise. `mine` soldiers against `theirs`.
fn at_war(ctx: &mut Ctx, mine: u16, theirs: u16) {
    waiting(ctx);
    TICK_COUNTER.set(ctx, 200);
    STATE.set_plans(ctx, 1);
    for list in TRAIN_LISTS {
        ctx.wr8(list, 0xff);
    }
    AI_UNIT_VALUES.set(ctx, SOLDIER as u32, 10);
    AI_UNIT_VALUES.set(ctx, PEASANT as u32, 30);
    for (threshold, v) in [(AI_BIG_ATTACK, 20), (AI_SMALL_ATTACK, 40), (AI_MIN_DEFENCE, 30), (AI_MIN_STOCK, 100)] {
        threshold.set(ctx, v);
    }
    for (clan, attitude) in [(HUMAN, 5), (OTHER, -3), (3, 7)] {
        set_attitude(ctx, AI, clan, attitude);
    }
    for slot in 1..=mine {
        put(ctx, slot, AI, SOLDIER, 0x1010 + slot);
        enlist(ctx, POOL, &[slot]);
    }
    for slot in 1..=theirs {
        put(ctx, 100 + slot, OTHER, SOLDIER, 0x2010 + slot);
    }
}

/// The plan's number (9 before the first plan) and its task.
fn war_plan(ctx: &mut Ctx) -> (u32, Vec<(u16, [u32; 3])>) {
    REC.set_plan(ctx, 99);
    let tasks = planned(ctx);
    (REC.plan(ctx), tasks)
}

const FOE: u32 = OTHER as u32;

#[test]
fn strength_decides_between_war_raid_and_waiting() {
    // (own soldiers, level, enemy soldiers, enemy stock) and the plan
    let cases = [
        ((5, 3, 9, 0), (1, vec![(WAR, [0, FOE, 5])])),
        ((3, 3, 9, 0), (1, vec![(WAR, [0, FOE, 5])])),
        ((5, 2, 9, 0), (6, vec![(WAR, [0, FOE, 6])])),
        ((4, 2, 2, 0), (8, vec![(RAID, [0, FOE, 3])])),
        ((2, 3, 2, 500), (8, vec![(RAID, [0, FOE, 3])])),
        ((4, 2, 3, 100), (9, vec![(WAR, [1, FOE, 2])])),
        ((4, 2, 3, 99), (0, vec![])),
    ];
    for ((mine, level, theirs, food), want) in cases {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        at_war(c, mine, theirs);
        AiClanB::at(CLAN).set_d1c(c, level);
        stock_up(c, OTHER, food, 0, 0);
        assert_eq!(war_plan(c), want, "{mine} at level {level} against {theirs} with {food}");
    }
}

#[test]
fn the_plan_waits_for_its_beat_and_its_switch() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    at_war(c, 5, 0);
    TICK_COUNTER.set(c, 201);
    assert_eq!(war_plan(c), (99, vec![]));
    TICK_COUNTER.set(c, 200);
    STATE.set_plans(c, 0);
    assert_eq!(war_plan(c), (99, vec![]));
    STATE.set_plans(c, 1);
    assert_eq!(war_plan(c).0, 6);
}

#[test]
fn only_soldiers_in_the_pool_that_live_are_its_strength() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    at_war(c, 5, 0);
    unit(c, 3).set_state(c, 4);
    assert_eq!(war_plan(c).0, 8);
    unit(c, 3).set_state(c, 7);
    squads::remove_unit(c, POOL, 5);
    squad(c, 9, &[5]);
    assert_eq!(war_plan(c).0, 8);
    enlist(c, POOL, &[5]);
    assert_eq!(war_plan(c).0, 6);
}

#[test]
fn the_enemys_strength_is_its_living_fighters() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    at_war(c, 0, 3);
    stock_up(c, OTHER, 200, 0, 0);
    assert_eq!(war_plan(c).0, 9);
    // Another clan's, a dead one and a peasant do not add to what is left.
    unit(c, 101).set_state(c, 0);
    put(c, 200, HUMAN, SOLDIER, 0x3010);
    put(c, 201, OTHER, PEASANT, 0x3011);
    assert_eq!(war_plan(c).0, 8);
    put(c, 799, OTHER, SOLDIER, 0x3012);
    assert_eq!(war_plan(c).0, 9, "the last slot counts");
}

#[test]
fn the_target_is_the_clan_liked_least() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    at_war(c, 5, 0);
    let target = |c: &mut Ctx| war_plan(c).1[0].1[1] as u8;
    assert_eq!(target(c), OTHER);
    set_attitude(c, AI, 3, -4);
    assert_eq!(target(c), 3);
    set_attitude(c, AI, HUMAN, -4);
    assert_eq!(target(c), HUMAN, "the first of two");
    // An ally is liked 25 better.
    for clan in [AI, HUMAN] {
        player(clan as u32).set_ally_mask(c, 1 << AI | 1 << HUMAN);
    }
    set_attitude(c, AI, HUMAN, -28);
    assert_eq!(target(c), 3);
    set_attitude(c, AI, HUMAN, -30);
    assert_eq!(target(c), HUMAN);
    // What it thinks of itself does not count.
    set_attitude(c, AI, AI, -50);
    assert_eq!(target(c), HUMAN);
}

/// Lets the clan train `kind` for `food`, with a building of type 3, from list `i`.
fn train(ctx: &mut Ctx, i: usize, kind: u8, food: u16) {
    ctx.wr_bytes(TRAIN_LISTS[i], &[kind, 3, 0xff]);
    ctx.wr8(KIND_PAIR_FLAGS + CLAN * 26 + kind as u32, 1);
    UnitStats::at(kind as u32).set_cost_potato(ctx, food);
    AiClan::at(CLAN).set_words(ctx, 3, 1);
}

#[test]
fn the_three_lists_share_the_stock() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    at_war(c, 0, 9);
    for (i, kind, food) in [(0, 11, 40), (1, 12, 40), (2, 13, 30)] {
        train(c, i, kind, food);
        REC.set_last_picked(c, i as u32, 0xff);
    }
    stock_up(c, AI, 100, 0, 0);
    let last = |c: &Ctx| [0, 1, 2].map(|i| REC.last_picked(c, i));
    assert_eq!(planned(c), [(3, [11, 0, 0]), (3, [12, 0, 0])]);
    assert_eq!(last(c), [11, 12, 0xff], "20 are left of the 100");
    assert_eq!(stock(CLAN, FOOD).amount(c), 100, "paid when the training starts");
    // The first is still in training: its list is left out, and the third has its turn.
    queue(c, 3, 11);
    assert_eq!(planned(c), [(3, [11, 0, 0]), (3, [12, 0, 0]), (3, [13, 0, 0])]);
    assert_eq!(last(c), [11, 12, 13]);
}

// The targets of a zone.

const ZONE: u32 = 3;
const TARGET: u16 = 9;
/// The health and the value of a unit.
type Enemy = (u16, u8);

/// Enemies in slots 1, 2, .. with this health and value as the zone's targets, and [`TARGET`], not
/// yet listed. The type of a unit is its value.
fn listed(ctx: &mut Ctx, all: &[Enemy], target: Enemy) {
    for kind in 0..26 {
        AI_UNIT_VALUES.set(ctx, kind, kind);
    }
    let slots = (1..).zip(all.iter().copied()).chain([(TARGET, target)]);
    for (slot, (health, value)) in slots {
        put(ctx, slot, OTHER, value, 0x1010 + slot).set_health(ctx, health);
    }
    let entries: Vec<_> = (1..).zip(all).map(|(slot, &(_, value))| (slot, 3, value as u16)).collect();
    set_targets(ctx, ZONE, &entries);
}

fn add(ctx: &mut Ctx, id: u16) -> bool {
    zone_add_target(ctx, CLAN, ZONE, id as u32) & 0xff != 0
}

fn order(ctx: &Ctx) -> Vec<u16> {
    targets(ctx, ZONE).into_iter().map(|t| t.0).collect()
}

#[test]
fn targets_are_kept_in_order_of_their_value() {
    let cases: [(&[Enemy], u8, &[u16]); 4] = [
        (&[], 5, &[TARGET]),
        (&[(50, 6), (50, 4), (50, 2)], 5, &[1, TARGET, 2, 3]),
        (&[(50, 6), (50, 4)], 7, &[TARGET, 1, 2]),
        (&[(50, 6), (50, 4)], 3, &[1, 2, TARGET]),
    ];
    for (all, value, want) in cases {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        listed(&mut ctx, all, (50, value));
        assert!(add(&mut ctx, TARGET));
        assert_eq!(order(&ctx), want);
        let place = want.iter().position(|&id| id == TARGET).unwrap();
        assert_eq!(targets(&ctx, ZONE)[place], (TARGET, 0, value as u16));
        assert!(targets(&ctx, ZONE).iter().all(|&(id, sent, _)| id == TARGET || sent == 3), "moved whole");
    }
}

#[test]
fn of_equal_value_the_weaker_goes_first_if_a_lesser_one_follows() {
    let cases: [(&[Enemy], &[u16]); 4] = [
        (&[(50, 5), (80, 5), (10, 2)], &[1, TARGET, 2, 3]),
        // The last of those that are stronger, not the first.
        (&[(70, 5), (80, 5), (10, 2)], &[1, TARGET, 2, 3]),
        (&[(50, 5), (60, 5), (10, 2)], &[1, 2, TARGET, 3]),
        // Without a lesser one the search never gets to it.
        (&[(50, 5), (80, 5)], &[1, 2, TARGET]),
    ];
    for (all, want) in cases {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        listed(&mut ctx, all, (60, 5));
        assert!(add(&mut ctx, TARGET));
        assert_eq!(order(&ctx), want);
    }
}

#[test]
fn c25_of_equal_value_the_weaker_always_goes_first() {
    let cases: [(&[Enemy], &[u16]); 7] = [
        (&[(50, 5), (80, 5), (10, 2)], &[1, TARGET, 2, 3]),
        // The first of those that are stronger.
        (&[(70, 5), (80, 5), (10, 2)], &[TARGET, 1, 2, 3]),
        (&[(50, 5), (60, 5), (10, 2)], &[1, 2, TARGET, 3]),
        // No lesser one is needed.
        (&[(50, 5), (80, 5)], &[1, TARGET, 2]),
        (&[(70, 5), (80, 5), (90, 5)], &[TARGET, 1, 2, 3]),
        (&[(50, 5), (55, 5)], &[1, 2, TARGET]),
        // The value still comes before all.
        (&[(90, 6), (70, 5), (10, 4)], &[1, TARGET, 2, 3]),
    ];
    for (all, want) in cases {
        let mut b = fixed_ai_world();
        let mut ctx = b.ctx();
        listed(&mut ctx, all, (60, 5));
        assert!(add(&mut ctx, TARGET));
        assert_eq!(order(&ctx), want);
    }
}

#[test]
fn c25_a_target_listed_behind_a_stronger_one_is_still_found() {
    // It was hurt since it was listed.
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    listed(c, &[(70, 5), (80, 5), (90, 5)], (60, 5));
    unit(c, 3).set_health(c, 10);
    assert!(!add(c, 3));
    assert_eq!(order(c), [1, 2, 3]);
}

#[test]
fn a_building_has_its_own_value_and_what_is_left_of_it() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    listed(c, &[(50, 5), (10, 2)], (0, 0));
    AI_BUILDING_VALUES.set(c, 3, 0x105);
    let house = |c: &mut Ctx, id: u16, damage: u16| {
        let b = build(c, id, OTHER, 3, 0x2010);
        b.set_progress(c, 100);
        b.set_alternate_progress(c, damage);
    };
    // Of the value only the low byte counts; 40 is less than the 50 of the first unit.
    house(c, 7, 60);
    assert!(add(c, BUILDING | 7));
    assert_eq!(targets(c, ZONE)[0], (BUILDING | 7, 0, 5));
    // 45 is more than that building's 40 and less than the unit's 50.
    house(c, 8, 55);
    assert!(add(c, BUILDING | 8));
    assert_eq!(order(c), [BUILDING | 7, BUILDING | 8, 1, 2]);
}

#[test]
fn a_new_target_is_attacked_at_once_and_a_known_one_only_when_nobody_was_sent() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    listed(c, &[], (50, 5));
    let free = |c: &mut Ctx| {
        fighter(c, 20, AI, 8, 0x1110);
        attacking(c, 20)
    };
    set_damage(c, 8, 5, 10);
    assert_eq!(free(c), None);
    let s = squad(c, 1, &[20]);
    ai_zone(CLAN, ZONE).set_squad(c, s);
    assert!(add(c, TARGET));
    assert_eq!((attacking(c, 20), targets(c, ZONE)), (Some((1, TARGET)), vec![(TARGET, 10, 5)]));
    free(c);
    enlist(c, s, &[]);
    unit(c, 20).set_squad_next(c, NONE);
    assert!(!add(c, TARGET));
    assert_eq!((attacking(c, 20), targets(c, ZONE)), (None, vec![(TARGET, 10, 5)]));
    zone_target(CLAN, ZONE, 0).set_sent(c, 0);
    assert!(!add(c, TARGET));
    assert_eq!((attacking(c, 20), targets(c, ZONE)), (Some((1, TARGET)), vec![(TARGET, 10, 5)]));
}

#[test]
fn what_the_clan_owns_and_a_33rd_target_are_refused() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    listed(c, &[], (50, 5));
    put(c, 1, AI, 5, 0x1010);
    build(c, 1, AI, 3, 0x2010);
    assert!(!add(c, 1) && !add(c, BUILDING | 1));
    assert_eq!(targets(c, ZONE), []);
    let mut full = vec![(300, 1, 1); 31];
    set_targets(c, ZONE, &full);
    assert!(add(c, TARGET));
    full.insert(0, (TARGET, 0, 5));
    assert_eq!(targets(c, ZONE), full);
    put(c, 10, OTHER, 6, 0x1010);
    assert!(!add(c, 10));
    assert_eq!(targets(c, ZONE), full);
}

#[test]
fn the_nearest_of_the_clans_stores() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = put(c, 1, AI, 0, 0x3030);
    for (i, id, tile) in [(1, 4, 0x3036), (2, 5, 0x3033), (7, 6, 0x3530)] {
        build(c, id, AI, 3, tile);
        AiClanB::at(CLAN).set_slots(c, i, id);
    }
    assert_eq!(nearest_building(c, 1), 5);
    u.set_next_tile(c, 0x3630);
    assert_eq!(nearest_building(c, 1), 6, "by the unit's second tile");
    // 32 tiles away is too far.
    u.set_next_tile(c, 0x3010);
    Building::at(6).set_tile(c, 0x3030);
    assert_eq!(nearest_building(c, 1), 0xffff);
    Building::at(6).set_tile(c, 0x302f);
    assert_eq!(nearest_building(c, 1), 6);
    u.set_owner(c, 4);
    assert_eq!(nearest_building(c, 1), 0xffff, "the monsters have none");
}

// The events of a unit.

const UNIT: u16 = 5;
const KIND: u8 = 9;

/// Unit [`UNIT`] of the computer (type [`KIND`]) in no squad, and its clan's squads of kinds 10 and
/// 11, each with a unit already.
fn eventful(ctx: &mut Ctx) -> (u32, u32) {
    put(ctx, 1, AI, 0, 0x1010);
    put(ctx, 2, AI, 0, 0x1011);
    put(ctx, UNIT, AI, KIND, 0x1012).set_squad(ctx, u32::MAX);
    (squad(ctx, 10, &[1]), squad(ctx, 11, &[2]))
}

fn event(ctx: &mut Ctx, event: u8) -> Vec<(u16, [u32; 3])> {
    unit_event(ctx, UNIT, event, 0);
    queued(ctx, CLAN)
}

fn squad_of(ctx: &Ctx) -> u32 {
    unit(ctx, UNIT as u32).squad(ctx)
}

/// A squad of kind 20 that waits for a unit of type `kind` for `task`.
fn vacancy(ctx: &mut Ctx, kind: u8, task: u32) -> u32 {
    let before = squads::head(ctx, CLAN, 20);
    let s = squad(ctx, 20, &[]);
    Squad::at(s).set_b1a(ctx, kind);
    Squad::at(s).set_d8(ctx, task as i32);
    Squad::at(s).set_d4(ctx, before);
    s
}

#[test]
fn event_41_moves_the_unit_to_the_squad_of_kind_10() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let (s10, _) = eventful(c);
    event(c, 0x41);
    assert_eq!((members(c, s10), squad_of(c)), (vec![1], u32::MAX), "in no squad: nothing");
    let s = squad(c, 1, &[UNIT]);
    assert_eq!(event(c, 0x41), []);
    assert_eq!((members(c, s), members(c, s10), squad_of(c)), (vec![], vec![UNIT, 1], s10));
}

#[test]
fn event_42_moves_it_on_to_whoever_waits_for_its_type_or_kind_11() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let (s10, s11) = eventful(c);
    enlist(c, s10, &[UNIT]);
    event(c, 0x42);
    assert_eq!((members(c, s10), members(c, s11), squad_of(c)), (vec![1], vec![UNIT, 2], s11));
    squads::remove_unit(c, s11, UNIT);
    enlist(c, s10, &[UNIT]);
    let task = queue(c, 5, 0);
    let s = vacancy(c, KIND, task);
    event(c, 0x42);
    assert_eq!((members(c, s10), members(c, s11), members(c, s)), (vec![1], vec![2], vec![UNIT]));
    assert_eq!((woken(c, task), Squad::at(s).b1a(c)), (Some(1), 0xff));
}

#[test]
fn event_43_asks_for_a_task_by_whether_its_type_is_wanted() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let (s10, _) = eventful(c);
    let slot = UNIT as u32;
    vacancy(c, KIND + 1, u32::MAX);
    assert_eq!(event(c, 0x43), [(9, [slot, 0, 0])]);
    assert_eq!(members(c, s10), [UNIT, 1]);
    squads::remove_unit(c, s10, UNIT);
    take_tasks(c, CLAN);
    let wanted = vacancy(c, KIND, u32::MAX);
    vacancy(c, KIND + 2, u32::MAX);
    assert_eq!(event(c, 0x43), [(0x17, [slot, 0, 0])]);
    assert_eq!((members(c, s10), members(c, wanted)), (vec![UNIT, 1], vec![]));
}

#[test]
fn a_missing_squad_of_kind_10_leaves_the_unit_alone() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    eventful(c);
    SQUAD_HEADS.set(c, CLAN * SQUAD_KINDS + 10, NULL_SQUAD as i32);
    assert_eq!(event(c, 0x43).len(), 1, "but the task is asked for");
    assert_eq!(squad_of(c), u32::MAX);
}

#[test]
fn event_44_lets_the_zone_and_the_waiting_task_know() {
    // The messages the squad's task waits for, and its answer.
    for (waits_for, answer) in [(0, None), (0b10, Some(-1)), (0b11, Some(1))] {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        eventful(c);
        let s = squad(c, 1, &[UNIT, 3]);
        put(c, 3, AI, 0, 0x1010).set_squad_next(c, NONE);
        put(c, 20, OTHER, 1, 0x1110);
        set_damage(c, KIND, 1, 10);
        unit(c, UNIT as u32).set_target(c, 20);
        set_targets(c, ZONE, &[(20, 30, 1)]);
        let (battle, own) = (queue(c, 5, 0), queue(c, 5, 0));
        ai_zone(CLAN, ZONE).set_task(c, battle);
        Squad::at(s).set_dc(c, ZONE as i32);
        Squad::at(s).set_d8(c, own as i32);
        Squad::at(s).set_d1c(c, waits_for);
        event(c, 0x44);
        assert_eq!((members(c, s), targets(c, ZONE)), (vec![3], vec![(20, 20, 1)]));
        assert_eq!((woken(c, battle), woken(c, own)), (Some(-1), answer));
    }
}

#[test]
fn event_44_without_a_zone_or_a_task_only_takes_the_unit_out() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    eventful(c);
    event(c, 0x44);
    let s = squad(c, 1, &[UNIT]);
    Squad::at(s).set_d1c(c, 1);
    let nobody = Task::at(u32::MAX);
    event(c, 0x44);
    assert_eq!((members(c, s), nobody.b5f(c)), (vec![], 0));
}

#[test]
fn events_45_and_46_put_it_in_the_pool_and_soldiers_ask_for_task_10() {
    for (e, soldier) in [(0x45, false), (0x45, true), (0x46, false), (0x46, true)] {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let (s10, _) = eventful(c);
        if e == 0x46 {
            enlist(c, s10, &[UNIT]);
        }
        UNIT_TYPE_MASKS.set(c, KIND as u32, if soldier { 1 << 9 } else { !(1 << 9) });
        let want = if soldier { vec![(0x10, [UNIT as u32, 0, 0])] } else { vec![] };
        assert_eq!(event(c, e), want);
        assert_eq!((members(c, POOL), members(c, s10)), (vec![UNIT], vec![1]));
    }
}

#[test]
fn a_waiting_squad_gets_the_new_unit_before_the_pool() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    eventful(c);
    let s = vacancy(c, KIND, u32::MAX);
    event(c, 0x45);
    assert_eq!((members(c, s), members(c, POOL)), (vec![UNIT], vec![]));
}

/// The events that the handlers of the squad's kind answer.
const HANDLED: [u8; 5] = [0x48, 0x49, 0x4a, 0x4b, 0x4c];

#[test]
fn each_event_has_its_own_handler() {
    const ARG: u16 = 0x2222;
    for with_handler in HANDLED {
        for sent in HANDLED {
            let mut b = ai_world();
            let mut ctx = b.ctx();
            let c = &mut ctx;
            let u = put(c, UNIT, AI, KIND, 0x1012);
            ai_squad(c, u, with_handler);
            unit_event(c, UNIT, sent, ARG);
            // The handler stores its argument as the unit's third tile; two events have none.
            let arg = if matches!(sent, 0x4a | 0x4b) { 0 } else { ARG };
            assert_eq!(u.goal(c), if sent == with_handler { arg } else { 0x1012 }, "{sent:#x}");
        }
    }
}

#[test]
fn a_squad_without_handlers_or_no_squad_ignores_them() {
    for no_squad in [false, true] {
        for e in HANDLED {
            let mut b = ai_world();
            let mut ctx = b.ctx();
            let c = &mut ctx;
            let u = put(c, UNIT, AI, KIND, 0x1012);
            ai_squad(c, u, e);
            Squad::at(POOL).set_b1b(c, 0xff);
            if no_squad {
                u.set_squad(c, u32::MAX);
            }
            unit_event(c, UNIT, e, 0x2222);
            assert_eq!((u.goal(c), u.state(c)), (0x1012, 7));
        }
    }
}

#[test]
fn event_4a_wakes_the_task_of_the_squads_zone() {
    for kind in [1, 0xff] {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let u = put(c, UNIT, AI, KIND, 0x1012);
        ai_squad(c, u, 0x4a);
        Squad::at(POOL).set_b1b(c, kind);
        Squad::at(POOL).set_dc(c, ZONE as i32);
        let t = queue(c, 5, 0);
        ai_zone(CLAN, ZONE).set_task(c, t);
        event(c, 0x4a);
        assert_eq!((woken(c, t), u.goal(c)), (Some(1), if kind == 1 { 0 } else { 0x1012 }));
    }
}

#[test]
fn event_4b_sends_a_unit_of_a_squad_without_a_kind_to_eat() {
    const FIELD: u8 = 0x43;
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = put(c, UNIT, AI, KIND, 0x1012);
    ai_squad(c, u, 0x4b);
    Squad::at(POOL).set_b1b(c, 0xff);
    u.set_rations(c, 1);
    set_class(c, 0x1016, FIELD, 0);
    event(c, 0x4b);
    assert_eq!((u.state(c), u.order(c), u.goal(c)), (0x13, 7, 0x1016));
}

#[test]
fn other_events_and_other_players_units_change_nothing() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let (s10, _) = eventful(c);
    let s = squad(c, 1, &[UNIT]);
    for e in [0x40, 0x47, 0x4d, 0xff] {
        assert_eq!(event(c, e), []);
    }
    unit(c, UNIT as u32).set_owner(c, HUMAN);
    for e in 0x41..=0x4c {
        assert_eq!(event(c, e), []);
    }
    assert_eq!((members(c, s), members(c, s10), squad_of(c)), (vec![UNIT], vec![1], s));
}

// The start of a mission.

const RELIGION: u32 = 3;
const FINISHED: u8 = 0xff;

/// A mission from the 7th on (all areas are open), with ten items in each area.
fn new_mission(ctx: &mut Ctx) {
    CAMPAIGN_MISSION.set(ctx, 7);
    for area in 0..4 {
        ITEM_COUNTS.set(ctx, area, 10);
    }
}

fn weights(ctx: &Ctx, clan: u32) -> [u8; 4] {
    [0, 1, 2, 3].map(|i| ClanState::at(clan).research_weights(ctx, i))
}

fn set_weights(ctx: &mut Ctx, v: [u8; 4]) {
    for (i, v) in (0..).zip(v) {
        STATE.set_research_weights(ctx, i, v);
    }
}

fn research_area(ctx: &Ctx, clan: u32) -> u8 {
    ResearchState::at(clan).area(ctx)
}

#[test]
fn clan_1_favours_the_military_and_clan_3_agriculture() {
    for (clan, favoured) in [(1, 1), (3, 0)] {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        new_mission(c);
        for other in 0..4 {
            player(other).set_controller(c, if other == clan { CONTROLLER_AI } else { CONTROLLER_HUMAN });
        }
        // The extra weight of the favourite, then the area.
        let [extra, pick] = next_draws(c, [20, 100], |d| d[0] > 9 && d[1] > 60);
        assert_eq!(init_clans(c), 0);
        let share = (70 - extra) / 3;
        let first = if favoured == 0 { 30 + extra } else { share };
        let second = first + if favoured == 1 { 30 + extra } else { share };
        let want = [first, second, second + share, 100];
        assert_eq!(weights(c, clan).map(u32::from), want);
        assert_eq!(research_area(c, clan) as usize, want.iter().position(|&w| pick < w).unwrap());
        assert_eq!(weights(c, HUMAN as u32), [0; 4], "no computer clan");
    }
}

#[test]
fn clan_2_draws_its_favourite() {
    for favourite in 0..4 {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        new_mission(c);
        let [_, extra, _] = next_draws(c, [4, 20, 100], |d| d[0] == favourite);
        init_clans(c);
        let share = (70 - extra) / 3;
        let mut sum = 0;
        for (i, w) in (0..3).zip(weights(c, CLAN)) {
            sum += if i == favourite { 30 + extra } else { share };
            assert_eq!(w as u32, sum, "area {i} of favourite {favourite}");
        }
        assert_eq!(weights(c, CLAN)[3], 100, "religion gets the rest");
    }
}

/// Sets up a clan with these weights and items found; its generator draws `draw` for the area.
/// The area it goes on with and its weights.
fn research(ctx: &mut Ctx, w: [u8; 4], found: [u8; 4], draw: u32) -> (u8, [u8; 4]) {
    set_weights(ctx, w);
    for (area, n) in (0..).zip(found) {
        ResearchState::at(CLAN).set_level(ctx, area, n);
    }
    ResearchState::at(CLAN).set_area(ctx, 9);
    next_draws(ctx, [100], |d| d[0] == draw);
    init_clans(ctx);
    (research_area(ctx, CLAN), weights(ctx, CLAN))
}

#[test]
fn the_area_is_drawn_by_weight_among_the_unfinished() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    let w = [10, 40, 70, 100];
    for (draw, area) in [(9, 0), (10, 1), (39, 1), (40, 2), (99, 3)] {
        assert_eq!(research(c, w, [9; 4], draw), (area, w));
    }
    // A finished area leaves its share to the next.
    assert_eq!(research(c, w, [0, 10, 0, 0], 20), (2, [10, FINISHED, 70, 100]));
    assert_eq!(research(c, [FINISHED; 4], [10; 4], 20), (9, [FINISHED; 4]), "all known: no change");
}

#[test]
fn religion_waits_for_mission_7() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    set_weights(c, [10, 40, 70, 100]);
    for (mission, area) in [(6, 1), (7, RELIGION as u8)] {
        CAMPAIGN_MISSION.set(c, mission);
        next_draws(c, [100, 100, 100], |d| d[0] > 70 && d[1] > 70 && (10..40).contains(&d[2]));
        init_clans(c);
        assert_eq!(research_area(c, CLAN), area);
    }
}

#[test]
fn with_religion_finished_a_high_draw_gives_an_area_that_does_not_exist() {
    // The original looks one byte past the weights, at the count of idle ticks, for the mark of a
    // finished area; only a count of 0xff would make it look for an unfinished one.
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    let (w, found) = ([10, 40, 70, 100], [10, 0, 0, 10]);
    let left = [FINISHED, 40, 70, FINISHED];
    assert_eq!(research(c, w, found, 80), (4, left));
    STATE.set_idle_ticks(c, 0xff);
    assert_eq!(research(c, w, found, 80), (1, left));
}

#[test]
fn c22_a_draw_past_the_last_open_area_is_made_again() {
    // Religion finished: (its draws from 70 on, 0 to 39 military, 40 to 69 civil).
    let (w, found) = ([10, 40, 70, 100], [10, 0, 0, 10]);
    for idle_ticks in [0, 0xff] {
        for first in 0..100 {
            let mut b = fixed_ai_world();
            let mut ctx = b.ctx();
            let c = &mut ctx;
            new_mission(c);
            STATE.set_idle_ticks(c, idle_ticks);
            let (area, left) = research(c, w, found, first);
            assert_eq!(left, [FINISHED, 40, 70, FINISHED]);
            match first {
                0..40 => assert_eq!(area, 1),
                40..70 => assert_eq!(area, 2),
                _ => assert!(area == 1 || area == 2, "{first}: {area}"),
            }
        }
    }
}

#[test]
fn c22_the_redrawn_area_follows_the_generator() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    ResearchState::at(CLAN).set_level(c, 3, 10);
    set_weights(c, [10, 40, 70, 100]);
    next_draws(c, [100, 100, 100], |d| d[0] >= 70 && d[1] >= 70 && (40..70).contains(&d[2]));
    init_clans(c);
    assert_eq!(research_area(c, CLAN), 2);
}

#[test]
fn c22_unfinished_areas_are_drawn_as_before() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    let w = [10, 40, 70, 100];
    for (draw, area) in [(9, 0), (10, 1), (39, 1), (40, 2), (99, 3)] {
        assert_eq!(research(c, w, [9; 4], draw), (area, w));
    }
    assert_eq!(research(c, w, [0, 10, 0, 0], 20), (2, [10, FINISHED, 70, 100]));
}

#[test]
fn c22_religion_alone_before_mission_7_ends_with_a_finished_area() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    let left = [FINISHED, FINISHED, FINISHED, 100];
    CAMPAIGN_MISSION.set(c, 6);
    assert_eq!(research(c, [10, 40, 70, 100], [10, 10, 10, 0], 80), (0, left), "9 does not exist");
    // An area it can have stays, religion does not.
    for (before, after) in [(1, 1), (2, 2), (3, 0), (4, 0)] {
        ResearchState::at(CLAN).set_area(c, before);
        init_clans(c);
        assert_eq!((research_area(c, CLAN), weights(c, CLAN)), (after, left));
    }
    CAMPAIGN_MISSION.set(c, 7);
    init_clans(c);
    assert_eq!(research_area(c, CLAN), 3, "its time has come");
}

#[test]
fn c22_a_clan_that_knows_everything_keeps_an_area_that_exists() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    assert_eq!(research(c, [10, 40, 70, 100], [10; 4], 80), (0, [FINISHED; 4]));
    for (before, after) in [(1, 1), (3, 3), (4, 0)] {
        ResearchState::at(CLAN).set_area(c, before);
        init_clans(c);
        assert_eq!((research_area(c, CLAN), weights(c, CLAN)), (after, [FINISHED; 4]));
    }
}

#[test]
fn c22_an_open_area_without_a_share_is_taken_when_no_draw_can_give_one() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    CAMPAIGN_MISSION.set(c, 6);
    assert_eq!(research(c, [0, 0, 0, 100], [10, 0, 0, 0], 50), (1, [FINISHED, 0, 0, 100]));
}

#[test]
fn a_clan_without_units_is_out_from_the_start() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    let tables = [AI_PHASE_A, AI_PHASE_B, AI_ZONE_TABLE_A];
    for (i, table) in (1..).zip(tables) {
        table.set(c, 0, i);
    }
    let values = |c: &Ctx| (AiClan::at(CLAN).phase_value(c), AiClanB::at(CLAN).d10(c), REC.d0(c));
    let state = |c: &Ctx| [STATE.started(c), STATE.b1(c), STATE.builds(c), STATE.plans(c), STATE.idle_ticks(c)];
    let busy = |c: &mut Ctx| {
        STATE.set_started(c, 5);
        STATE.set_b1(c, 5);
        STATE.set_builds(c, 5);
        STATE.set_plans(c, 5);
        STATE.set_idle_ticks(c, 5);
    };
    busy(c);
    put(c, 1, HUMAN, 0, 0x1010);
    put(c, 2, AI, 0, 0x1011).set_state(c, 4);
    init_clans(c);
    assert_eq!((STATE.eliminated(c), state(c), values(c)), (1, [5; 5], (0, 0, 0)));
    put(c, 799, AI, 0, 0x1012);
    init_clans(c);
    assert_eq!((STATE.eliminated(c), state(c), values(c)), (0, [0, 0, 1, 0, 0], (1, 2, 3)));
}

#[test]
fn the_rest_of_the_ai_starts_afresh() {
    const MONSTER: u8 = 0x14;
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    new_mission(c);
    queue(c, 5, 0);
    squad(c, 12, &[]);
    ai_zone(CLAN, ZONE).set_tile(c, 0x1010);
    CLAN_STATE_TAIL.set(c, 3, 9);
    stock_up(c, AI, 60, 0, 0);
    build(c, 1, AI, 3, 0x1010);
    put(c, 1, AI, 0, 0x1010);
    put(c, 2, AI, 0, 0x1011);
    let monster = put(c, 3, NOBODY, MONSTER, 0x1012);
    assert_eq!(init_clans(c), 0);
    assert_eq!((queued(c, CLAN), squads::head(c, CLAN, 12)), (vec![], -1));
    assert_eq!((ai_zone(CLAN, ZONE).tile(c), CLAN_STATE_TAIL.get(c, 3)), (u32::MAX, 0));
    assert_eq!(members(c, POOL), [2, 1]);
    assert_eq!((AiClan::at(CLAN).words(c, 3), AiEcon::at(CLAN).stock(c, 0)), (1, 60));
    assert_eq!((monster.owner(c), members(c, monster.squad(c))), (4, vec![3]));
}
