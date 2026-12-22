//! Tests of [`super::unit_events`]: what a computer clan does when one of its buildings reports
//! something, and the reactions of its units and squads.

use super::unit_events::*;
use crate::buildings::test_world::*;
use crate::layout::ai::*;
use crate::layout::units::{Unit, unit};
use crate::port::{Ctx, Mem};

const REC: AiClan = AiClan::at(CLAN);
const STORE: u8 = 3;

/// The line of tasks waiting for events of the clan's buildings, as (kind bits, subject).
fn waiting(ctx: &mut Ctx, wants: &[(u8, u32)]) -> Vec<u32> {
    let all = wait_in_line(ctx, wants);
    REC.set_waiting(ctx, all.first().map_or(-1, |&t| t as i32));
    all
}

fn slots(ctx: &Ctx) -> [u16; 3] {
    [0, 1, 2].map(|i| AiClanB::at(CLAN).slots(ctx, i))
}

#[test]
fn a_new_building_wakes_the_tasks_waiting_for_its_type() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    house(c, 7, AI, STORE, 0x1010);
    // Kind bit 1 (added); only the first and the third want a store.
    let t = waiting(c, &[(2, STORE as u32), (2, 5), (2, STORE as u32), (4, STORE as u32)]);
    building_event(c, 7, 1, 0);
    assert_eq!(slots(c), [7, NONE, NONE], "the store is remembered");
    assert_eq!([0, 1, 2, 3].map(|i| woken(c, t[i])), [Some(1), None, Some(1), None]);
    assert_eq!(line(c, REC.waiting(c)), [t[1], t[3]]);
    // Another type is not kept in the slots.
    house(c, 8, AI, 5, 0x2020);
    building_event(c, 8, 1, 0);
    assert_eq!(slots(c), [7, NONE, NONE]);
}

#[test]
fn a_lost_building_is_counted_out_and_the_waits_for_it_end() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    house(c, 7, AI, STORE, 0x1010);
    building_event(c, 7, 1, 0);
    REC.set_words(c, STORE as u32, 4);
    REC.set_d6c(c, 9);
    // The event is bit 2: the second wanted another one, and is told it failed.
    let t = waiting(c, &[(4, 7), (2, 7), (4, 8)]);
    building_event(c, 7, 2, 0);
    assert_eq!((REC.words(c, STORE as u32), REC.d6c(c), slots(c)), (3, 8, [NONE; 3]));
    assert_eq!([0, 1, 2].map(|i| woken(c, t[i])), [Some(1), Some(-1), None]);
    assert_eq!(line(c, REC.waiting(c)), [t[2]]);
}

#[test]
fn a_change_wakes_the_tasks_waiting_for_the_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    house(c, 7, AI, STORE, 0x1010);
    let t = waiting(c, &[(8, 7), (4, 7)]);
    building_event(c, 7, 3, 0);
    assert_eq!([0, 1].map(|i| woken(c, t[i])), [Some(1), Some(-1)]);
    assert_eq!(slots(c), [NONE; 3]);
}

#[test]
fn a_unit_seen_near_a_building_becomes_a_target_or_a_task() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    house(c, 7, AI, STORE, 0x1010);
    put(c, 3, OTHER, 0, 0x1414);
    AI_UNIT_VALUES.set(c, 0, 5);
    building_event(c, 7, 4, 3);
    assert_eq!(take_tasks(c, CLAN), [(0x13, [7, 0, 0])], "no zone there yet");
    crate::ai::zones::add_zone(c, CLAN, 0x1414, 3, u32::MAX);
    building_event(c, 7, 4, 3);
    assert_eq!((take_tasks(c, CLAN), targets(c, 0)), (vec![], vec![(3, 0, 5)]));
}

#[test]
fn only_the_computers_own_buildings_report() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    house(c, 7, OTHER, STORE, 0x1010);
    house(c, 8, NOBODY, STORE, 0x2020);
    REC.set_words(c, STORE as u32, 4);
    let t = waiting(c, &[(2, STORE as u32)]);
    for id in [7, 8] {
        building_event(c, id, 1, 0);
        building_event(c, id, 2, 0);
    }
    assert_eq!((slots(c), REC.words(c, STORE as u32), woken(c, t[0])), ([NONE; 3], 4, None));
    // Events outside 1 to 4 do nothing.
    house(c, 9, AI, STORE, 0x3030);
    building_event(c, 9, 0, 0);
    building_event(c, 9, 5, 0);
    assert_eq!((slots(c), woken(c, t[0])), ([NONE; 3], None));
}

#[test]
fn a_fleeing_unit_goes_into_the_nearest_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = put(c, 3, AI, 0, 0x1410);
    u.set_tile_7e(c, 0x1420);
    house(c, 7, AI, STORE, 0x1414);
    AiClanB::at(CLAN).set_slots(c, 0, 7);
    flee_to_nearest_building(c, 3);
    assert_eq!((u.state(c), u.tile_7e(c), u.word_c2(c)), (0x13, 0x1414, 7));
    assert_eq!((c.rd16(u.addr + 0xa0), c.rd16(u.addr + 0xa2)), (7, 0x1420), "what it did is kept");
}

#[test]
fn with_no_building_to_flee_to_the_unit_is_fed() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = put(c, 3, AI, 0, 0x1410);
    u.set_full_rations(c, 9);
    u.set_hunger(c, 5);
    flee_to_nearest_building(c, 3);
    assert_eq!((u.state(c), u.rations(c), u.hunger(c)), (7, 9, 0));
    // One that already flees is left as it is.
    u.set_state(c, 0x13);
    u.set_hunger(c, 5);
    flee_to_nearest_building(c, 3);
    assert_eq!(u.hunger(c), 5);
}

#[test]
fn an_attack_on_a_unit_marks_the_zone_it_is_in() {
    for (step, _) in
        [(zone_or_task_1f as fn(&mut Ctx, u32, u32), 0x1f), (zone_or_task_1e, 0x1e), (zone_or_task_20, 0x20)]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        put(c, 1, AI, 0, 0x1010);
        put(c, 2, OTHER, 0, 0x1414);
        AI_UNIT_VALUES.set(c, 0, 5);
        crate::ai::zones::add_zone(c, CLAN, 0x1414, 3, u32::MAX);
        let task = queue(c, 0x30, 0);
        ai_zone(CLAN, 0).set_task(c, task);
        step(c, 1, 2);
        assert_eq!((targets(c, 0), woken(c, task)), (vec![(2, 0, 5)], Some(-1)));
    }
}

#[test]
fn an_attack_outside_any_zone_starts_a_task() {
    for (step, cmd) in
        [(zone_or_task_1f as fn(&mut Ctx, u32, u32), 0x1f), (zone_or_task_1e, 0x1e), (zone_or_task_20, 0x20)]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let s = squad(c, 1, &[]);
        put(c, 1, AI, 0, 0x3030).set_squad(c, s);
        put(c, 2, OTHER, 0, 0x1414);
        step(c, 1, 2);
        assert_eq!(take_tasks(c, CLAN), [(cmd, [OTHER as u32, 0x1414, s])]);
        assert_eq!((ai_zone(CLAN, 0).tile(c), ai_zone(CLAN, 0).radius(c)), (0x1414, 5));
    }
}

#[test]
fn an_attack_near_an_own_building_is_reported_for_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    put(c, 1, AI, 0, 0x3030);
    put(c, 2, OTHER, 0, 0x1414);
    house(c, 7, AI, STORE, 0x1818);
    stand(c, 7, 0x1818);
    zone_or_task_1f(c, 1, 2);
    assert_eq!(take_tasks(c, CLAN), [(0x13, [7, 0, 0])]);
    assert_eq!(ai_zone(CLAN, 0).tile(c), u32::MAX);
}

/// A unit of the computer in a squad with a battle in zone 0, and its foe.
fn squad_with_zone(ctx: &mut Ctx) -> u32 {
    put(ctx, 1, AI, 0, 0x1010);
    let s = squad(ctx, 1, &[1]);
    put(ctx, 2, OTHER, 0, 0x1414);
    AI_UNIT_VALUES.set(ctx, 0, 5);
    AI_BUILDING_VALUES.set(ctx, 5, 8);
    crate::ai::zones::add_zone(ctx, CLAN, 0x1414, 3, s);
    let task = queue(ctx, 0x30, 0);
    ai_zone(CLAN, 0).set_task(ctx, task);
    task
}

#[test]
fn a_target_seen_by_a_unit_goes_to_its_squads_zone() {
    for f in [squad_target_unit as fn(&mut Ctx, u32, u32), squad_target_unit_copy] {
        let mut b = town();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let task = squad_with_zone(c);
        f(c, 1, 2);
        assert_eq!((targets(c, 0), woken(c, task)), (vec![(2, 0, 5)], Some(-1)));
    }
}

#[test]
fn a_building_seen_by_a_unit_is_a_target_too() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let task = squad_with_zone(c);
    house(c, 7, OTHER, 5, 0x1818);
    squad_target_building(c, 1, 7);
    assert_eq!((targets(c, 0), woken(c, task)), (vec![(BUILDING | 7, 0, 8)], Some(-1)));
}

#[test]
fn only_dangerous_types_are_made_a_target() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let task = squad_with_zone(c);
    // A worker is no danger.
    put(c, 3, OTHER, 9, 0x1515);
    squad_target_if_type(c, 1, 3);
    assert_eq!((targets(c, 0), woken(c, task)), (vec![], None));
    squad_target_if_type(c, 1, 2);
    assert_eq!(targets(c, 0), [(2, 0, 5)]);
}

#[test]
fn a_squad_without_a_zone_takes_no_target() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    put(c, 1, AI, 0, 0x1010);
    squad(c, 1, &[1]);
    put(c, 2, OTHER, 0, 0x1414);
    squad_target_unit(c, 1, 2);
    assert_eq!(targets(c, 0), []);
}

const RULES: u32 = 0x6c_1000;
const RULE_TABLE: u32 = 0x498b38;

/// A rule: unit type, state, phase (0xff: any), unit event, mask bit, width and offset of the value,
/// building event, width and offset of the building id.
struct Rule(u8, u8, u8, u8, u8, u8, u16, u8, u8, u16);

/// Gives table 2 these rules.
fn rules(ctx: &mut Ctx, all: &[Rule]) {
    ctx.wr32(RULE_TABLE + 8, RULES);
    let mut at = RULES;
    for r in all {
        let bytes = [r.0, r.1, r.2, r.3, r.4, r.5];
        ctx.wr_bytes(at, &bytes);
        ctx.wr16(at + 6, r.6);
        ctx.wr8(at + 8, r.7);
        ctx.wr8(at + 9, r.8);
        ctx.wr16(at + 10, r.9);
        at += 12;
    }
    ctx.wr8(at, 0xff);
}

/// Unit 1 in squad `s` that waits for message `pending` with its task; the unit's state is 5.
fn waiting_squad(ctx: &mut Ctx, pending: u32) -> (u32, u32, Unit) {
    let u = put(ctx, 1, AI, 0, 0x1010);
    let s = squad(ctx, 1, &[1]);
    u.set_state(ctx, 5);
    let task = queue(ctx, 0x30, 0);
    let rec = Squad::at(s);
    rec.set_w16(ctx, 2);
    rec.set_d1c(ctx, pending);
    rec.set_d8(ctx, task as i32);
    (s, task, u)
}

#[test]
fn a_change_of_state_answers_the_waiting_task_with_the_rules_value() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let (s, task, u) = waiting_squad(c, 0b100);
    u.set_dest(c, 1234);
    rules(
        c,
        &[
            Rule(0, 7, 0xff, 0, 1, 0, 0, 0, 0, 0),
            Rule(1, 5, 0xff, 0, 1, 0, 0, 0, 0, 0),
            Rule(0, 5, 3, 0, 1, 0, 0, 0, 0, 0),
            Rule(0, 5, 0xff, 0, 2, 2, 0x80, 0, 0, 0),
        ],
    );
    unit_state_changed(c, 1);
    assert_eq!((woken(c, task), Squad::at(s).d1c(c)), (Some(1234), 0));
    assert_eq!((c.rd8(u.addr + 0x10a), c.rd8(u.addr + 0x10b)), (5, 0));
    // Nothing changed since: nothing happens, whatever the squad waits for.
    Squad::at(s).set_d1c(c, 0b100);
    Task::at(task).set_b5f(c, 0);
    unit_state_changed(c, 1);
    assert_eq!((woken(c, task), Squad::at(s).d1c(c)), (None, 0b100));
}

#[test]
fn a_message_that_was_not_waited_for_answers_no() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let (s, task, u) = waiting_squad(c, 0b1000);
    u.set_phase(c, 4);
    rules(c, &[Rule(0, 5, 4, 0, 2, 0, 0, 0, 0, 0)]);
    state_changed_if_kind_1(c, 2, 1);
    assert_eq!(woken(c, task), None, "kind 1 only");
    state_changed_if_kind_1(c, 1, 1);
    assert_eq!((woken(c, task), Squad::at(s).d1c(c)), (Some(-1), 0));
}

#[test]
fn a_change_of_phase_alone_is_a_change() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let (_, task, u) = waiting_squad(c, 1);
    rules(c, &[Rule(0, 5, 2, 0, 0, 0, 0, 0, 0, 0)]);
    c.wr8(u.addr + 0x10a, 5);
    c.wr8(u.addr + 0x10b, 1);
    u.set_phase(c, 2);
    unit_state_changed(c, 1);
    // A value with no width or offset is 1.
    assert_eq!(woken(c, task), Some(1));
}

#[test]
fn nothing_answers_without_a_wait_or_a_matching_rule() {
    for case in 0..5 {
        let mut b = town();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let (s, task, u) = waiting_squad(c, 1);
        rules(c, &[Rule(0, 5, 0xff, 0, 0, 0, 0, 0, 0, 0)]);
        let rec = Squad::at(s);
        match case {
            0 => rec.set_d1c(c, 0),
            1 => rec.set_w16(c, 0xffff),
            2 => rec.set_w16(c, 3),
            3 => u.set_kind(c, 4),
            _ => u.set_owner(c, OTHER),
        }
        unit_state_changed(c, 1);
        assert_eq!(woken(c, task), None, "case {case}");
        assert_eq!(rec.d1c(c) != 0, case != 0, "case {case}");
    }
}

#[test]
fn a_rule_can_raise_events_for_the_unit_and_a_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let (s, task, u) = waiting_squad(c, 1);
    house(c, 7, AI, STORE, 0x2020);
    u.set_order_target(c, 7);
    // Event 0x44: the unit leaves its squad; event 3: the tasks waiting for building 7 go on.
    rules(c, &[Rule(0, 5, 0xff, 0x44, 0, 0, 0, 3, 2, 0xc0)]);
    let t = waiting(c, &[(8, 7)]);
    unit_state_changed(c, 1);
    assert_eq!((members(c, s), woken(c, t[0]), woken(c, task)), (vec![], Some(1), Some(1)));
}

#[test]
fn a_unit_that_lost_its_target_goes_home() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = put(c, 1, AI, 0, 0x1010);
    squad(c, 1, &[1]);
    u.set_tile_7c(c, 0x1111);
    u.set_target(c, 9);
    assert_eq!(unit_retarget(c, 1), crate::layout::units::UNITS_PTR.get(c));
    assert_eq!((u.tile_7e(c), u.target(c), u.state(c)), (0x1111, NONE, 2));
}

#[test]
fn a_unit_turns_to_the_next_target_of_its_squads_zone() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = fighter(c, 1, AI, 0, 0x1412);
    let s = squad(c, 1, &[1]);
    fighter(c, 2, OTHER, 0, 0x1413);
    fighter(c, 3, OTHER, 0, 0x1414);
    set_damage(c, 0, 0, 3);
    AI_UNIT_VALUES.set(c, 0, 5);
    crate::ai::zones::add_zone(c, CLAN, 0x1414, 5, s);
    set_targets(c, 0, &[(2, 0, 5), (3, 0, 5)]);
    u.set_target_mode(c, 1);
    u.set_target(c, 2);
    assert_eq!(unit_retarget(c, 1) & 0xffff, 3);
    assert_eq!((targets(c, 0), attacking(c, 1)), (vec![(3, 3, 5)], Some((1, 3))));
}

#[test]
fn a_building_target_is_taken_off_by_its_number() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let u = fighter(c, 1, AI, 0, 0x1412);
    let s = squad(c, 1, &[1]);
    house(c, 7, OTHER, 5, 0x1818);
    crate::ai::zones::add_zone(c, CLAN, 0x1414, 3, s);
    set_targets(c, 0, &[(BUILDING | 7, 0, 8)]);
    u.set_target_mode(c, 3);
    u.set_target(c, 7);
    unit_retarget(c, 1);
    assert_eq!(targets(c, 0), []);
    assert_eq!(unit(c, 1).target(c), NONE);
}
