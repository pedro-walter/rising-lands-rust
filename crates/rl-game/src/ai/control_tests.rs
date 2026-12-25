//! Tests of [`super::control`]: picking a unit to train, the target lists of the zones and which
//! units go against which target.

use super::control::*;
use super::squads;
use super::test_world::*;
use crate::layout::ai::*;
use crate::layout::units::*;
use crate::port::{Ctx, Mem};

const REC: AiClanC = AiClanC::at(CLAN);
const ZONE: u32 = 3;

// Small helpers.

#[test]
fn only_a_computer_clan_thinks_about_a_proposal() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    start_proposal_task(&mut ctx, OTHER, HUMAN);
    assert_eq!(queued(&ctx, HUMAN as u32), []);
    start_proposal_task(&mut ctx, OTHER, AI);
    assert_eq!(queued(&ctx, CLAN), [(0x28, [OTHER as u32, 0, 0])]);
}

#[test]
fn the_task_of_a_zone_is_woken() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let t = queue(&mut ctx, 5, 0);
    ai_zone(CLAN, ZONE).set_task(&mut ctx, t);
    let last = Task::at(u32::MAX);
    reset_zone_task(&mut ctx, CLAN, ZONE + 1, 7);
    assert_eq!((woken(&ctx, t), last.b5f(&ctx)), (None, 0), "no task there");
    reset_zone_task(&mut ctx, CLAN, ZONE, 7);
    assert_eq!(woken(&ctx, t), Some(7));
}

#[test]
fn the_distance_of_two_tiles_is_squared() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    assert_eq!(tile_dist_sq(&mut ctx, 0x1013, 0x1410), 3 * 3 + 4 * 4);
    assert_eq!(tile_dist_sq(&mut ctx, 0x00ff, 0xff00), 2 * 255 * 255);
}

#[test]
fn a_random_building_of_the_clan_and_type() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assert_eq!(random_building_tile(c, AI, 3), 0xffff);
    for (id, owner, kind) in [(2, AI, 3), (3, OTHER, 3), (4, AI, 4), (999, AI, 3)] {
        build(c, id, owner, kind, 0x1000 + id);
    }
    for (n, tile) in [(0, 0x1002), (1, 0x1000 + 999)] {
        next_random(c, |r| r % 2 == n);
        assert_eq!(random_building_tile(c, AI, 3), tile);
    }
}

#[test]
fn a_unit_goes_to_its_own_tile_and_forgets_its_target() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = put(c, 1, AI, 0, 0x1010);
    u.set_next_tile(c, 0x1212);
    u.set_state(c, 1);
    u.set_target(c, 5);
    assert_eq!(send_unit_to_tile(c, 1), UNITS_PTR.get(c));
    assert_eq!((u.state(c), u.goal(c), u.target(c)), (2, 0x1212, NONE));
}

// The start of a mission.

/// The bit of the unit types that go into the squad of kind 9.
const SOLDIERS: u32 = 1 << 9;

#[test]
fn soldiers_worth_enough_for_the_buildings_leave_the_pool() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    UNIT_TYPE_MASKS.set(c, 1, SOLDIERS);
    UNIT_TYPE_MASKS.set(c, 2, !SOLDIERS);
    AI_UNIT_VALUES.set(c, 1, 4);
    for (slot, kind) in [(1, 1), (2, 2), (3, 1), (4, 1), (5, 1)] {
        put(c, slot, AI, kind, 0x1010 + slot);
    }
    enlist(c, POOL, &[1, 2, 3, 4, 5]);
    // 5 for each of the two buildings: the third soldier makes it 12.
    AiClan::at(CLAN).set_d6c(c, 2);
    REC.set_d8(c, 5);
    let taken = |c: &mut Ctx, clan: u32| {
        let z = ai_zone(clan, 15);
        z.set_tile(c, 0x1010);
        z.set_squad(c, 8);
        z.set_radius(c, 8);
        z.set_target_count(c, 8);
        z
    };
    let (mine, spare, other) = (taken(c, CLAN), taken(c, 4), taken(c, OTHER as u32));
    ai_zone(CLAN, 15).set_task(c, 8);
    assert_eq!(init_zones(c), 0);
    let guard = REC.squad(c);
    assert_eq!((guard, squads::head(c, CLAN, 9)), (1, 1));
    assert_eq!((members(c, guard as u32), members(c, POOL)), (vec![4, 3, 1], vec![2, 5]));
    assert_eq!([0, 1, 2].map(|i| REC.last_picked(c, i)), [0xff; 3]);
    for z in [mine, spare] {
        assert_eq!((z.tile(c), z.squad(c), z.radius(c), z.target_count(c)), (u32::MAX, u32::MAX, 0, 0));
    }
    assert_eq!(mine.task(c), u32::MAX);
    assert_eq!(other.tile(c), 0x1010, "no computer clan");
}

#[test]
fn soldiers_all_leave_when_they_are_worth_too_little() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    UNIT_TYPE_MASKS.set(c, 1, SOLDIERS);
    AI_UNIT_VALUES.set(c, 1, 4);
    put(c, 1, AI, 1, 0x1010);
    put(c, 2, AI, 1, 0x1011);
    enlist(c, POOL, &[1, 2]);
    AiClan::at(CLAN).set_d6c(c, 100);
    REC.set_d8(c, 1);
    init_zones(c);
    assert_eq!((members(c, 1), members(c, POOL)), (vec![2, 1], vec![]));
}

#[test]
fn soldiers_worth_just_enough_are_enough() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    UNIT_TYPE_MASKS.set(c, 1, SOLDIERS);
    AI_UNIT_VALUES.set(c, 1, 5);
    for slot in 1..=3 {
        put(c, slot, AI, 1, 0x1010 + slot);
    }
    enlist(c, POOL, &[1, 2, 3]);
    AiClan::at(CLAN).set_d6c(c, 2);
    REC.set_d8(c, 5);
    init_zones(c);
    assert_eq!((members(c, 1), members(c, POOL)), (vec![2, 1], vec![3]));
}

#[test]
fn the_squad_number_0_gets_no_soldiers() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    UNIT_TYPE_MASKS.set(c, 1, SOLDIERS);
    AiClan::at(CLAN).set_d6c(c, 100);
    REC.set_d8(c, 1);
    let pool = squad(c, 0, &[]);
    squads::free(c, CLAN, 0);
    put(c, 1, AI, 1, 0x1010);
    enlist(c, pool, &[1]);
    init_zones(c);
    assert_eq!((REC.squad(c), members(c, 0), members(c, pool)), (0, vec![], vec![1]));
}

// Training.

const LIST: u32 = SCRATCH;
/// The three budgets: food, stone and metal, a word each.
const BUDGETS: u32 = SCRATCH + 0x100;
const TRAIN: u16 = 3;

/// The clan may train the types of `list` (type, building needed) and has every building.
fn trainer(ctx: &mut Ctx, list: &[(u8, u8)]) {
    for (i, &(kind, needs)) in (0..).zip(list) {
        ctx.wr_bytes(LIST + 2 * i, &[kind, needs]);
        ctx.wr8(KIND_PAIR_FLAGS + CLAN * 26 + kind as u32, 1);
        AiClan::at(CLAN).set_words(ctx, needs as u32, 1);
    }
    ctx.wr8(LIST + 2 * list.len() as u32, 0xff);
}

fn cost(ctx: &mut Ctx, kind: u32, food: u16, stone: u16, metal: u16) {
    let s = UnitStats::at(kind);
    s.set_cost_potato(ctx, food);
    s.set_cost_rock(ctx, stone);
    s.set_cost_piece(ctx, metal);
}

/// Picks from the list with these budgets; `last` is the type picked the time before. The type,
/// and what is left of the budgets.
fn pick(ctx: &mut Ctx, budgets: [u16; 3], last: u32) -> (u32, [u16; 3]) {
    let at = [0, 2, 4].map(|o| BUDGETS + o);
    for (at, v) in at.into_iter().zip(budgets) {
        ctx.wr16(at, v);
    }
    let kind = ctx.with_stack(12, |ctx, sp| {
        ctx.wr32(sp + 4, at[2]);
        ctx.wr32(sp + 8, last);
        pick_unit_to_train(ctx, CLAN, LIST, at[0], at[1])
    });
    (kind, at.map(|a| ctx.rd16(a)))
}

const NOTHING: u32 = 0xff;

#[test]
fn a_unit_the_budgets_cover_is_trained_and_paid() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    trainer(c, &[(7, 3)]);
    cost(c, 7, 30, 20, 10);
    // Some food must be left; the others may run out.
    assert_eq!(pick(c, [31, 20, 10], 0xff), (7, [1, 0, 0]));
    assert_eq!(take_tasks(c, CLAN), [(TRAIN, [7, 0, 0])]);
    for short in [[30, 20, 10], [31, 19, 10], [31, 20, 9]] {
        assert_eq!(pick(c, short, 0xff), (NOTHING, short));
    }
    assert_eq!(take_tasks(c, CLAN), []);
}

#[test]
fn a_type_that_is_not_allowed_or_lacks_its_building_is_passed_over() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    trainer(c, &[(7, 3), (8, 4), (9, 5)]);
    // Whoever guards the buildings makes no difference.
    put(c, 1, AI, 7, 0x1010);
    put(c, 2, AI, 7, 0x1011);
    squad(c, 9, &[1, 2]);
    let flags = |c: &Ctx| [7, 8, 9].map(|k| REC.train(c, k));
    assert_eq!((pick(c, [9; 3], 0xff).0, flags(c)), (7, [1, 1, 1]));
    c.wr8(KIND_PAIR_FLAGS + CLAN * 26 + 7, 0);
    assert_eq!((pick(c, [9; 3], 0xff).0, flags(c)), (8, [0, 1, 1]));
    AiClan::at(CLAN).set_words(c, 4, 0);
    assert_eq!((pick(c, [9; 3], 0xff).0, flags(c)), (9, [0, 0, 1]));
    AiClan::at(CLAN).set_words(c, 5, 0);
    assert_eq!((pick(c, [9; 3], 0xff).0, flags(c)), (NOTHING, [0, 0, 0]));
}

#[test]
fn when_the_first_type_is_too_dear_the_next_is_not_tried() {
    // The original asks for the same entry again, as often as there are types to choose from.
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    trainer(c, &[(7, 3), (8, 3)]);
    for dear in [(50, 0, 0), (0, 0, 50)] {
        cost(c, 7, dear.0, dear.1, dear.2);
        assert_eq!(pick(c, [9; 3], 0xff), (NOTHING, [9; 3]));
    }
    assert_eq!(queued(c, CLAN), []);
}

#[test]
fn c24_when_a_type_is_too_dear_the_next_are_tried_in_turn() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    trainer(c, &[(7, 3), (8, 3), (9, 3), (10, 3)]);
    c.wr8(KIND_PAIR_FLAGS + CLAN * 26 + 8, 0);
    // Too dear in food (some must be left) or stone, then in metal, which is looked at by itself.
    for dear in [(9, 0, 0), (0, 10, 0), (0, 0, 10)] {
        cost(c, 7, dear.0, dear.1, dear.2);
        cost(c, 9, 1, 2, 3);
        assert_eq!(pick(c, [9; 3], 0xff), (9, [8, 7, 6]), "8 is not allowed");
        assert_eq!(take_tasks(c, CLAN), [(TRAIN, [9, 0, 0])]);
        cost(c, 9, dear.0, dear.1, dear.2);
        assert_eq!(pick(c, [9; 3], 0xff), (10, [9; 3]));
        cost(c, 10, dear.0, dear.1, dear.2);
        take_tasks(c, CLAN);
        assert_eq!(pick(c, [9; 3], 0xff), (NOTHING, [9; 3]), "all too dear");
        assert_eq!(take_tasks(c, CLAN), []);
        cost(c, 10, 0, 0, 0);
    }
    // The first that can be paid still comes first.
    cost(c, 7, 1, 1, 1);
    assert_eq!(pick(c, [9; 3], 0xff), (7, [8; 3]));
}

#[test]
fn c24_a_type_listed_twice_does_not_lead_past_the_end_of_the_list() {
    // Counted for its first entry, struck off by the second: more counted than there are to try.
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    trainer(c, &[(7, 3), (7, 4)]);
    AiClan::at(CLAN).set_words(c, 4, 0);
    // The end mark is no type, whatever the byte says that would be its flag.
    REC.set_train(c, 0xff, 1);
    assert_eq!((pick(c, [9; 3], 0xff), queued(c, CLAN)), ((NOTHING, [9; 3]), vec![]));
}

#[test]
fn nothing_is_picked_while_the_last_one_is_in_training() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    trainer(c, &[(7, 3)]);
    queue(c, TRAIN, 8);
    assert_eq!(pick(c, [9; 3], 8).0, NOTHING);
    assert_eq!(REC.train(c, 7), 0, "not even looked at");
    assert_eq!(pick(c, [9; 3], 7).0, 7, "that one is done");
    // Without a last one what is in training does not matter.
    assert_eq!(pick(c, [9; 3], 0xff).0, 7);
}

// The targets of a zone.

#[test]
fn a_target_is_struck_off_the_list() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for slot in 1..=4 {
        put(c, slot, OTHER, 0, 0x1010 + slot);
    }
    build(c, 1, OTHER, 3, 0x1210);
    let house = BUILDING | 1;
    let all = [(1, 10, 9), (house, 11, 8), (3, 12, 7), (1, 13, 6)];
    set_targets(c, ZONE, &all);
    for (id, left) in [(4, vec![0, 1, 2, 3]), (house, vec![0, 2, 3]), (1, vec![2, 3]), (3, vec![3]), (1, vec![])] {
        zone_remove_target(c, CLAN, ZONE, id as u32);
        assert_eq!(targets(c, ZONE), left.iter().map(|&i: &usize| all[i]).collect::<Vec<_>>());
    }
}

#[test]
fn what_the_clan_owns_is_not_struck_off() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    put(c, 1, AI, 0, 0x1010);
    build(c, 1, AI, 3, 0x1210);
    let all = [(1, 0, 1), (BUILDING | 1, 0, 1), (NONE, 0, 1)];
    set_targets(c, ZONE, &all);
    for (id, _, _) in all {
        zone_remove_target(c, CLAN, ZONE, id as u32);
    }
    assert_eq!(targets(c, ZONE), all);
}

#[test]
fn a_unit_that_leaves_takes_its_damage_off_the_target() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = put(c, 1, AI, 7, 0x1010);
    put(c, 2, OTHER, 8, 0x1011);
    let house = BUILDING | 1;
    set_damage(c, 7, 8, 30);
    set_damage(c, 7, TO_BUILDINGS, 5);
    for (target, sent, left) in [(2, 30, 0), (2, 100, 70), (2, 29, 0), (house, 6, 1), (house, 4, 0)] {
        set_targets(c, ZONE, &[(9, 50, 1), (target, sent, 1), (target, 50, 1)]);
        u.set_target(c, target);
        zone_unit_leaves(c, 1, ZONE);
        assert_eq!(targets(c, ZONE), [(9, 50, 1), (target, left, 1), (target, 50, 1)]);
    }
    let same = targets(c, ZONE);
    for target in [NONE, 3] {
        u.set_target(c, target);
        zone_unit_leaves(c, 1, ZONE);
    }
    zone_unit_leaves(c, 0xffff, ZONE);
    assert_eq!(targets(c, ZONE), same, "no target, another one, no unit");
}

// The attack.

const SOLDIER: u8 = 7 + 1;
const VICTIM: u8 = 0;
const ENEMY: u16 = 20;
/// In reach of [`fighter`]s at 0x101x, and not.
const NEAR: u16 = 0x1210;
const FAR: u16 = 0x3030;

/// A squad of soldiers at these tiles (slots 1, 2, ..) on zone [`ZONE`], which do 10 points of
/// damage, against [`ENEMY`] at [`NEAR`].
fn assault(ctx: &mut Ctx, soldiers: &[u16], health: u16) {
    set_damage(ctx, SOLDIER, VICTIM, 10);
    let slots: Vec<u16> = (1..).take(soldiers.len()).collect();
    for (&slot, &tile) in slots.iter().zip(soldiers) {
        fighter(ctx, slot, AI, SOLDIER, tile);
    }
    let s = squad(ctx, 1, &slots);
    ai_zone(CLAN, ZONE).set_squad(ctx, s);
    fighter(ctx, ENEMY, OTHER, VICTIM, NEAR).set_health(ctx, health);
    set_targets(ctx, ZONE, &[(9, 1, 1), (ENEMY, 0, 1)]);
}

fn attack(ctx: &mut Ctx) -> Vec<u16> {
    zone_attack(ctx, ai_zone(CLAN, ZONE).addr, 1);
    (1..10).filter(|&slot| attacking(ctx, slot).is_some()).collect()
}

const AT_IT: Option<(u8, u16)> = Some((1, ENEMY));

#[test]
fn those_in_reach_attack_first() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assault(c, &[FAR, 0x1010, FAR + 1, 0x1011, 0x1012], 20);
    assert_eq!(attack(c), [2, 4], "the damage of two is enough");
    assert_eq!((attacking(c, 2), targets(c, ZONE)), (AT_IT, vec![(9, 1, 1), (ENEMY, 20, 1)]));
    assert_eq!(attack(c), [2, 4], "enough are on their way");
}

#[test]
fn the_rest_come_until_the_damage_is_enough() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assault(c, &[FAR, 0x1010, FAR + 1, FAR + 2], 25);
    assert_eq!(attack(c), [1, 2, 3]);
    assert_eq!(targets(c, ZONE)[1], (ENEMY, 30, 1));
    // The enemy gets better: the last one goes as well, and then there is nobody left.
    unit(c, ENEMY as u32).set_health(c, 100);
    assert_eq!(attack(c), [1, 2, 3, 4]);
    assert_eq!(targets(c, ZONE)[1], (ENEMY, 40, 1));
}

#[test]
fn who_is_busy_or_harmless_stays() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assault(c, &[0x1010, 0x1011, 0x1012], 100);
    unit(c, 1).set_target(c, 9);
    unit(c, 2).set_kind(c, SOLDIER + 3);
    assert_eq!(attack(c), [3]);
    assert_eq!(targets(c, ZONE)[1], (ENEMY, 10, 1));
}

#[test]
fn a_building_needs_what_is_left_of_it() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assault(c, &[FAR, 0x1010, FAR + 1, FAR + 2], 0);
    set_damage(c, SOLDIER, TO_BUILDINGS, 10);
    let house = build(c, 4, OTHER, 3, NEAR);
    house.set_progress(c, 100);
    house.set_alternate_progress(c, 85);
    set_targets(c, ZONE, &[(9, 1, 1), (BUILDING | 4, 0, 1)]);
    assert_eq!(attack(c), [1, 2]);
    assert_eq!((attacking(c, 2), targets(c, ZONE)[1]), (Some((3, 4)), (BUILDING | 4, 20, 1)));
}

#[test]
fn an_empty_or_missing_squad_attacks_nothing() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    assault(c, &[0x1010], 100);
    let empty = squad(c, 1, &[]);
    for s in [empty, NULL_SQUAD] {
        ai_zone(CLAN, ZONE).set_squad(c, s);
        assert_eq!(attack(c), []);
    }
    assert_eq!(targets(c, ZONE)[1], (ENEMY, 0, 1));
}
