//! Tests of [`super::economy`]: the count of a clan's buildings, what it builds next, and the step
//! that decides by the stock which tasks to start.

use super::economy::*;
use super::squads;
use super::test_world::*;
use crate::layout::TICK_COUNTER;
use crate::layout::ai::*;
use crate::layout::buildings::{BUILDING_TYPE_ENABLED, Building};
use crate::layout::economy::{FOOD, Storage, stock};
use crate::layout::players::{CONTROLLER_AI, ClanState, player};
use crate::layout::units::Unit;
use crate::port::{Ctx, Mem};

const REC: AiClan = AiClan::at(CLAN);
const ECO: AiEcon = AiEcon::at(CLAN);
const TUNING: AiClanB = AiClanB::at(CLAN);
const STATE: ClanState = ClanState::at(CLAN);

const STORE: u8 = 3;
const FARM: u8 = 4;
const WORKER: u8 = 9;

// Counting the buildings.

#[test]
fn a_clan_counts_its_buildings_by_type() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for (id, owner, kind) in [(1, AI, STORE), (2, AI, FARM), (3, AI, STORE), (4, OTHER, STORE), (5, AI, STORE)] {
        build(c, id, owner, kind, 0x1010 + 4 * id);
    }
    Building::at(5).set_state(c, 0);
    // Old counts, the second half (those planned) too.
    for i in 0..AiClan::WORDS_LEN {
        REC.set_words(c, i, 7);
        AiClan::at(OTHER as u32).set_words(c, i, 7);
    }
    REC.set_d6c(c, 7);
    REC.set_waiting(c, 7);
    assert_eq!(scan_buildings(c), 0);
    let counts: Vec<_> = (0..AiClan::WORDS_LEN).map(|i| REC.words(c, i)).collect();
    let mut want = vec![0; AiClan::WORDS_LEN as usize];
    want[STORE as usize] = 2;
    want[FARM as usize] = 1;
    assert_eq!((counts, REC.d6c(c), REC.waiting(c)), (want, 3, -1));
    assert_eq!([0, 1, 2].map(|i| TUNING.slots(c, i)), [1, 3, NONE], "the stores");
    assert_eq!(AiClan::at(OTHER as u32).words(c, 0), 7, "no computer clan");
}

#[test]
fn workers_are_sorted_by_what_they_do() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for (slot, kind, state) in [(1, WORKER, 7), (2, WORKER, 0xe), (3, WORKER, 2), (4, 0, 7), (5, WORKER, 7)] {
        put(c, slot, AI, kind, 0x1010 + slot).set_state(c, state);
    }
    enlist(c, POOL, &[1, 2, 3, 4, 5]);
    scan_buildings(c);
    let (idle, busy) = (REC.squad_11(c), REC.squad_10(c));
    assert_eq!((squads::head(c, CLAN, 11), squads::head(c, CLAN, 10)), (idle, busy));
    assert_eq!((members(c, idle as u32), members(c, busy as u32)), (vec![5, 1], vec![2]));
    assert_eq!(members(c, POOL), [4], "a worker on another job is in no squad");
}

#[test]
fn without_two_free_squads_the_workers_stay_in_the_pool() {
    for free in 0..2 {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        put(c, 1, AI, WORKER, 0x1010);
        enlist(c, POOL, &[1]);
        for i in 0..Squad::COUNT - free {
            Squad::at(i).set_used(c, 1);
        }
        REC.set_waiting(c, 7);
        assert_eq!(scan_buildings(c), 0);
        let squad_10 = if free == 0 { -1 } else { 99 };
        assert_eq!((REC.squad_10(c), members(c, POOL), REC.waiting(c)), (squad_10, vec![1], -1));
        assert_eq!(REC.squad_11(c), if free == 0 { 0 } else { -1 }, "asked for only after the other");
    }
}

// What to build and repair.

/// The build list of `phase`: the types and how many the clan wants of each.
fn build_list(ctx: &mut Ctx, phase: u32, wants: &[(u8, u8)]) {
    let at = SCRATCH + phase * 0x40;
    AI_BUILD_LISTS.set(ctx, phase, at);
    for (i, &(kind, n)) in (0..).zip(wants) {
        ctx.wr_bytes(at + 2 * i, &[kind, n]);
    }
}

/// A clan that follows the build list of phase 1 and may build every type, on its beat (one in 10).
fn builder(ctx: &mut Ctx, wants: &[(u8, u8)]) {
    REC.set_phase(ctx, 1);
    REC.set_phase_value(ctx, 10);
    TICK_COUNTER.set(ctx, 20);
    STATE.set_builds(ctx, 1);
    for kind in 0..22 {
        BUILDING_TYPE_ENABLED.set(ctx, CLAN * 22 + kind, 1);
    }
    build_list(ctx, 1, wants);
}

fn builds(ctx: &mut Ctx) -> Vec<(u16, [u32; 3])> {
    assert_eq!(queue_builds(ctx, CLAN), 0);
    take_tasks(ctx, CLAN)
}

const BUILD: u16 = 1;
const REPAIR: u16 = 2;

#[test]
fn damaged_buildings_are_repaired_one_task_each() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    builder(c, &[]);
    for (id, owner, damage) in [(1, AI, 5), (2, AI, 0), (3, OTHER, 5), (4, AI, 1), (5, AI, 5), (6, AI, 5)] {
        build(c, id, owner, STORE, 0x1010).set_alternate_progress(c, damage);
    }
    Building::at(5).set_state(c, 0);
    queue(c, REPAIR, 4);
    assert_eq!(builds(c), [(REPAIR, [4, 0, 0]), (REPAIR, [1, 0, 0]), (REPAIR, [6, 0, 0])]);
    // Repairs do not depend on the switch that stops new buildings, but keep to the beat.
    STATE.set_builds(c, 0);
    assert_eq!(builds(c).len(), 3);
    TICK_COUNTER.set(c, 21);
    assert_eq!(builds(c), []);
}

#[test]
fn the_first_of_every_type_comes_before_a_second_of_any() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    builder(c, &[(STORE, 3), (FARM, 2)]);
    let mut order = vec![];
    while let [(BUILD, [kind, 0, 0])] = builds(c)[..] {
        order.push(kind as u8);
        REC.set_words(c, kind, REC.words(c, kind) + 1);
    }
    assert_eq!(order, [STORE, FARM, STORE, FARM, STORE]);
}

#[test]
fn a_building_on_order_counts_as_built() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    builder(c, &[(STORE, 2), (FARM, 1)]);
    REC.set_words(c, STORE as u32, 1);
    REC.set_words(c, 22 + STORE as u32, 1);
    assert_eq!(builds(c), [(BUILD, [FARM as u32, 0, 0])]);
    REC.set_words(c, 22 + FARM as u32, 1);
    assert_eq!(builds(c), []);
}

#[test]
fn a_type_the_clan_may_not_build_is_passed_over() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    builder(c, &[(STORE, 1), (FARM, 1)]);
    BUILDING_TYPE_ENABLED.set(c, CLAN * 22 + STORE as u32, 0);
    assert_eq!(builds(c), [(BUILD, [FARM as u32, 0, 0])]);
}

#[test]
fn the_phase_picks_the_list_and_ten_is_the_most_of_a_type() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    builder(c, &[(STORE, 1)]);
    build_list(c, 3, &[(FARM, 50)]);
    REC.set_phase(c, 3);
    REC.set_words(c, FARM as u32, 9);
    assert_eq!(builds(c), [(BUILD, [FARM as u32, 0, 0])]);
    REC.set_words(c, FARM as u32, 10);
    assert_eq!(builds(c), []);
    // The last of the 22 entries counts too.
    build_list(c, 3, &[[(0, 0); 21].as_slice(), &[(STORE, 1)]].concat());
    assert_eq!(builds(c), [(BUILD, [STORE as u32, 0, 0])]);
    STATE.set_builds(c, 0);
    assert_eq!(builds(c), []);
}

// The tasks that wait for an event.

#[test]
fn an_event_wakes_the_tasks_that_wait_for_its_subject() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // Event 2: the answer is yes to those that wait for it, no to the rest.
    let t = wait_in_line(c, &[(0b100, 5), (0b100, 6), (0b010, 5), (0b100, 6)]);
    REC.set_waiting(c, t[0] as i32);
    reclaim_tasks(c, REC.addr, 2, 5);
    assert_eq!([0, 1, 2, 3].map(|i| woken(c, t[i])), [Some(1), None, Some(-1), None]);
    assert_eq!(line(c, REC.waiting(c)), [t[1], t[3]]);
    assert_eq!([0, 1, 2, 3].map(|i| Task::at(t[i]).wanted_kind(c)), [0xff, 0b100, 0xff, 0b100]);
}

#[test]
fn event_1_wakes_only_those_that_wait_for_nothing_else() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let t = wait_in_line(c, &[(0b100, 5), (0b110, 5), (0b010, 6), (0b010, 5)]);
    REC.set_waiting(c, t[0] as i32);
    reclaim_tasks(c, REC.addr, 1, 5);
    assert_eq!([0, 1, 2, 3].map(|i| woken(c, t[i])), [None, None, None, Some(1)]);
    assert_eq!(line(c, REC.waiting(c)), t[..3]);
}

#[test]
fn of_two_neighbours_woken_together_the_second_stays_in_line() {
    // The original unlinks the second from the first, which is out of the line already.
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let t = wait_in_line(c, &[(0b100, 6), (0b100, 5), (0b100, 5), (0b100, 7)]);
    REC.set_waiting(c, t[0] as i32);
    reclaim_tasks(c, REC.addr, 2, 5);
    assert_eq!((woken(c, t[1]), woken(c, t[2])), (Some(1), Some(1)));
    assert_eq!(line(c, REC.waiting(c)), [t[0], t[2], t[3]]);
    // At the front of the line both leave.
    REC.set_waiting(c, t[1] as i32);
    Task::at(t[1]).set_next_waiting(c, t[2] as i32);
    reclaim_tasks(c, REC.addr, 2, 5);
    assert_eq!(line(c, REC.waiting(c)), [t[3]]);
}

#[test]
fn c23_neighbours_woken_together_all_leave_the_line() {
    // (event, the tasks' subjects, those left); subject 5 is woken.
    let cases: [(u32, &[u32], &[usize]); 6] = [
        (2, &[6, 5, 5, 7], &[0, 3]),
        (2, &[6, 5, 5, 5, 7, 5, 5], &[0, 4]),
        (2, &[5, 5, 6, 5], &[2]),
        (2, &[5, 5, 5], &[]),
        (2, &[6, 7], &[0, 1]),
        (1, &[6, 5, 5, 7], &[0, 3]),
    ];
    for (event, subjects, left) in cases {
        let mut b = fixed_ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let wants: Vec<_> = subjects.iter().map(|&s| (1 << event, s)).collect();
        let t = wait_in_line(c, &wants);
        REC.set_waiting(c, t[0] as i32);
        reclaim_tasks(c, REC.addr, event, 5);
        for (&task, &subject) in t.iter().zip(subjects) {
            assert_eq!(woken(c, task), (subject == 5).then_some(1), "{subjects:?}");
        }
        let want: Vec<_> = left.iter().map(|&i| t[i]).collect();
        assert_eq!(line(c, REC.waiting(c)), want, "{subjects:?}");
    }
}

#[test]
fn c23_a_task_that_waits_for_no_event_is_taken_out_and_not_woken() {
    for wants in [[(0xff, 5), (0b100, 6), (0b100, 6)], [(0b100, 6), (0xff, 5), (0xff, 5)]] {
        for fixed in [false, true] {
            let mut b = if fixed { fixed_ai_world() } else { ai_world() };
            let mut ctx = b.ctx();
            let c = &mut ctx;
            let t = wait_in_line(c, &wants);
            REC.set_waiting(c, t[0] as i32);
            reclaim_tasks(c, REC.addr, 2, 5);
            let stray: Vec<_> = t.iter().zip(wants).filter(|(_, w)| w.0 == 0xff).map(|(&t, _)| t).collect();
            assert!(stray.iter().all(|&t| woken(c, t).is_none() == fixed));
            if fixed {
                let want: Vec<_> = t.iter().copied().filter(|t| !stray.contains(t)).collect();
                assert_eq!(line(c, REC.waiting(c)), want);
            }
        }
    }
}

// The economy.

#[test]
fn the_economy_starts_from_the_stock_with_nothing_opened() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for i in 0..AiEcon::STRIDE {
        for clan in [CLAN, OTHER as u32] {
            c.wr8(AiEcon::at(clan).addr + i, 0x55);
        }
    }
    stock_up(c, AI, 60, 40, 20);
    assert_eq!(init_economy(c), 0);
    assert_eq!([0, 1, 2].map(|k| ECO.stock(c, k)), [60, 40, 20]);
    assert_eq!([0, 1, 2].map(|k| ECO.before(c, k)), [60, 40, 20]);
    assert_eq!([0, 1, 2].map(|k| ECO.taken(c, k)), [0; 3]);
    assert!((0..10).all(|k| ECO.sites(c, k) == u32::MAX));
    assert_eq!((ECO.site_next(c), ECO.site_count(c)), (0, 0));
    assert_eq!((ECO.waiting(c), ECO.d7c(c), ECO.d80(c)), (-1, -1, -1));
    assert!((0..8).all(|k| TUNING.slots(c, k) == NONE));
    assert_eq!((ECO.opened_3(c), ECO.opened_4(c)), (0, 0));
    assert_eq!((squads::head(c, CLAN, 7), squads::head(c, CLAN, 3)), (1, 2));
    assert_eq!(TUNING.d10(c), 0x5555_5555, "the tuning stays");
    assert_eq!(AiEcon::at(OTHER as u32).stock(c, 0), 0x5555_5555, "no computer clan");
}

#[test]
fn the_economy_needs_two_squads() {
    for (free, ok) in [(1, false), (2, true)] {
        let mut b = ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        for i in 0..Squad::COUNT - free {
            Squad::at(i).set_used(c, 1);
        }
        SQUAD_NEXT_FREE.set(c, 90);
        ECO.set_opened_3(c, 9);
        assert_eq!(init_economy(c), if ok { 0 } else { 0x1a1a_000f });
        assert_eq!(ECO.opened_3(c), if ok { 0 } else { 9 });
    }
}

/// A step every 10 ticks, and it is time.
fn on_the_beat(ctx: &mut Ctx) {
    TUNING.set_d10(ctx, 10);
    TICK_COUNTER.set(ctx, 20);
}

fn step(ctx: &mut Ctx) -> Vec<(u16, [u32; 3])> {
    assert_eq!(economy_step(ctx, CLAN), 0);
    take_tasks(ctx, CLAN)
}

#[test]
fn the_opening_waits_for_a_store_and_a_farm() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    on_the_beat(c);
    c.wr32(AI_PHASE_A + 4, 0x77);
    c.wr32(AI_ZONE_TABLE_A + 4, 0x88);
    assert_eq!(step(c), []);
    REC.set_words(c, STORE as u32, 1);
    TICK_COUNTER.set(c, 21);
    assert_eq!(step(c), [], "off the beat");
    TICK_COUNTER.set(c, 30);
    assert_eq!(step(c), [(0xb, [0; 3]), (0xc, [0; 3])]);
    assert_eq!(step(c), [], "only once");
    assert_eq!((STATE.started(c), STATE.plans(c)), (0, 0));
    REC.set_words(c, FARM as u32, 1);
    assert_eq!(step(c), [(0x15, [0; 3])]);
    assert_eq!((STATE.started(c), STATE.plans(c)), (1, 1));
    assert_eq!((REC.phase(c), REC.phase_value(c), AiClanC::at(CLAN).d0(c)), (1, 0x77, 0x88));
}

/// What every step past the opening asks for.
const ALWAYS: (u16, [u32; 3]) = (4, [0; 3]);
/// The food the clan of [`going`] wants to have; a growth by 10 is not enough for it.
const GOAL: u16 = 100;

/// A clan past its opening that had `before` food at the last step and has `now`.
fn going(ctx: &mut Ctx, before: u16, now: u16) {
    on_the_beat(ctx);
    STATE.set_started(ctx, 1);
    TUNING.set_quad(ctx, 0, GOAL as u32);
    TUNING.set_d18(ctx, 10);
    TUNING.set_d1c(ctx, 9);
    ECO.set_stock(ctx, 0, before as u32);
    stock_up(ctx, AI, now, 0, 0);
}

fn switches(ctx: &Ctx) -> (u8, u8) {
    (STATE.builds(ctx), STATE.plans(ctx))
}

#[test]
fn growing_food_lets_the_clan_build_and_fight_once_there_is_enough() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    going(c, GOAL - 11, GOAL);
    assert_eq!(step(c), [ALWAYS]);
    assert_eq!((TUNING.d1c(c), switches(c)), (1, (0, 0)));
    assert_eq!((ECO.before(c, 0), ECO.stock(c, 0)), (GOAL as u32 - 11, GOAL as u32));
    going(c, GOAL - 10, GOAL + 1);
    assert_eq!(step(c), [(0x15, [0; 3]), ALWAYS]);
    assert_eq!((TUNING.d1c(c), switches(c)), (0, (1, 1)));
    // Not twice.
    going(c, GOAL - 10, GOAL + 1);
    queue(c, 0x15, 0);
    assert_eq!(step(c), [(0x15, [0; 3]), ALWAYS]);
}

#[test]
fn enough_food_that_does_not_grow_asks_for_more() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    going(c, GOAL - 9, GOAL + 1);
    assert_eq!(step(c), [(0xb, [0; 3]), ALWAYS]);
    assert_eq!((TUNING.d1c(c), switches(c)), (2, (0, 0)));
    going(c, GOAL + 50, GOAL + 1);
    queue(c, 0xb, 0);
    assert_eq!(step(c), [(0xb, [0; 3]), ALWAYS]);
}

#[test]
fn a_shortage_stops_first_the_building_then_the_war() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    STATE.set_builds(c, 1);
    STATE.set_plans(c, 1);
    for (want, mood) in [((0, 1), 9), ((0, 0), 9), ((0, 0), 3)] {
        going(c, GOAL - 10, GOAL);
        assert_eq!(step(c), [ALWAYS]);
        assert_eq!((switches(c), TUNING.d1c(c)), (want, mood));
    }
}

#[test]
fn a_shortage_is_first_met_with_task_8_when_it_is_allowed() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    STATE.set_b1(c, 1);
    STATE.set_builds(c, 1);
    going(c, 50, 50);
    assert_eq!(step(c), [(8, [0; 3]), ALWAYS]);
    assert_eq!(switches(c), (1, 0), "nothing is stopped yet");
    // It is on its way: wait for it.
    queue(c, 8, 0);
    assert_eq!(step(c), [(8, [0; 3]), ALWAYS]);
    assert_eq!(switches(c), (1, 0));
    // A task of kind 0xa, or the training of a unit of type 5, leaves nothing to do but stop.
    queue(c, 3, 6);
    assert_eq!(step(c), [(3, [6, 0, 0]), (8, [0; 3]), ALWAYS], "another type");
    for (kind, key) in [(0xa, 0), (3, 5)] {
        STATE.set_builds(c, 1);
        queue(c, kind, key);
        assert_eq!(step(c), [(kind, [key, 0, 0]), ALWAYS]);
        assert_eq!(switches(c), (0, 0));
    }
}

#[test]
fn the_standing_tasks_are_queued_once() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    going(c, 0, 0);
    REC.set_words(c, 5, 1);
    assert_eq!(step(c), [ALWAYS, (6, [0; 3])]);
    queue(c, 6, 0);
    queue(c, 4, 0);
    assert_eq!(step(c), [(6, [0; 3]), ALWAYS]);
}

#[test]
fn nearly_full_stores_ask_for_another() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let store = (BUILD, [STORE as u32, 0, 0]);
    going(c, 0, 0);
    // Two stores of 100; what was there from the start (the floor) takes no room, nor does metal.
    let fill = |c: &mut Ctx, food, stone| {
        stock_up(c, AI, food, stone, 500);
        Storage::at(CLAN).set_count(c, 2);
        Storage::at(CLAN).set_capacity(c, 100);
        stock(CLAN, FOOD).set_theft_floor(c, 30);
        ECO.set_stock(c, 0, food as u32);
    };
    fill(c, 130, 85);
    TUNING.set_quad(c, 0, 1000);
    assert_eq!(step(c), [ALWAYS]);
    fill(c, 130, 86);
    assert_eq!(step(c), [ALWAYS, store]);
    queue(c, BUILD, FARM as u32);
    assert_eq!(step(c), [(BUILD, [FARM as u32, 0, 0]), ALWAYS, store]);
    queue(c, BUILD, STORE as u32);
    assert_eq!(step(c), [store, ALWAYS]);
}

#[test]
fn the_sites_take_turns() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    AI_SITES.set(c, 4);
    for (i, (key, taken)) in (0..).zip([(10, 0), (11, 5), (12, u32::MAX), (13, 5)]) {
        ECO.set_sites(c, 2 * i, key);
        ECO.set_sites(c, 2 * i + 1, taken);
    }
    let visit = |c: &mut Ctx| {
        going(c, 0, 0);
        step(c)
    };
    assert_eq!(visit(c), [ALWAYS], "no site");
    ECO.set_site_count(c, 3);
    let order: Vec<_> = (0..5).map(|_| visit(c)[0]).collect();
    assert_eq!(order, [10, 11, 13, 10, 11].map(|key| (0xd, [key, 0, 0])));
    // The last one is gone: the search goes on from the first.
    ECO.set_sites(c, 7, u32::MAX);
    assert_eq!((ECO.site_next(c), visit(c)[0], ECO.site_next(c)), (2, (0xd, [10, 0, 0]), 1));
}

#[test]
fn the_stock_goes_to_the_waiting_tasks_in_turn() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    on_the_beat(c);
    stock_up(c, AI, 50, 10, 7);
    let (food, stone, metal) = (0, 1, 2);
    let t = wait_in_line(c, &[(food, 30), (food, 21), (stone, 10), (metal, 8), (food, 20)]);
    ECO.set_waiting(c, t[0] as i32);
    economy_step(c, CLAN);
    // 30 of the 50 are gone when the second asks for 21, but the last still gets its 20.
    assert_eq!([0, 1, 2, 3, 4].map(|i| woken(c, t[i])), [Some(1), None, Some(1), None, Some(1)]);
    assert_eq!(line(c, ECO.waiting(c)), [t[1], t[3]]);
    assert_eq!([0, 1, 2].map(|k| ECO.stock(c, k)), [0, 0, 7]);
    assert_eq!([0, 1, 2].map(|k| ECO.taken(c, k) as i32), [-50, -10, 0]);
    assert_eq!([0, 1, 2].map(|i| Task::at(t[i]).wanted_kind(c)), [0xff, 0, 0xff]);
    assert_eq!(stocks(c, AI), (50, 10, 7), "it is only set aside");
}

#[test]
fn of_two_neighbours_served_together_the_second_stays_in_line() {
    // As in `reclaim_tasks`: the second is unlinked from the first, which has left already.
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    on_the_beat(c);
    stock_up(c, AI, 50, 0, 0);
    let t = wait_in_line(c, &[(0, 60), (0, 10), (0, 10), (0, 60)]);
    ECO.set_waiting(c, t[0] as i32);
    economy_step(c, CLAN);
    assert_eq!((woken(c, t[1]), woken(c, t[2])), (Some(1), Some(1)));
    assert_eq!(line(c, ECO.waiting(c)), [t[0], t[2], t[3]]);
}

/// Where the economy step finds the "stock" of a task with the kind 0xff, and what is taken of it:
/// among the zones of clan 0.
const STRAY: [u32; 2] = [ECO.addr + 0xff * 4, ECO.addr + 0x20 + 0xff * 4];

/// Fills [`STRAY`], then makes a step with these tasks in line; the tasks, and those left in line.
fn serve(ctx: &mut Ctx, wants: &[(u8, u32)]) -> (Vec<u32>, Vec<u32>) {
    on_the_beat(ctx);
    stock_up(ctx, AI, 50, 0, 0);
    for at in STRAY {
        ctx.wr32(at, 1000);
    }
    let t = wait_in_line(ctx, wants);
    ECO.set_waiting(ctx, t[0] as i32);
    economy_step(ctx, CLAN);
    let left = line(ctx, ECO.waiting(ctx));
    (t, left)
}

#[test]
fn a_served_task_left_in_line_takes_from_the_zones_of_clan_0() {
    let zones = AiClanC::at(0).addr..AiClanC::at(1).addr;
    assert!(STRAY.iter().all(|at| zones.contains(at)));
    let mut b = ai_world();
    let mut ctx = b.ctx();
    serve(&mut ctx, &[(0, 60), (0, 10), (0, 10), (0, 60)]);
    assert_eq!(STRAY.map(|at| ctx.rd32(at)), [1000; 2]);
    economy_step(&mut ctx, CLAN);
    assert_eq!(STRAY.map(|at| ctx.rd32(at)), [990, 990]);
}

#[test]
fn c23_neighbours_served_together_all_leave_the_line() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let (t, left) = serve(c, &[(0, 60), (0, 10), (0, 10), (0, 10), (0, 60), (0, 5), (0, 5)]);
    assert_eq!([0, 1, 2, 3, 4, 5, 6].map(|i| woken(c, t[i]).is_some()), [false, true, true, true, false, true, true]);
    assert_eq!(left, [t[0], t[4]]);
    economy_step(c, CLAN);
    assert_eq!(line(c, ECO.waiting(c)), left);
    assert_eq!(STRAY.map(|at| c.rd32(at)), [1000; 2]);
    // At the front of the line too.
    let (t, left) = serve(c, &[(0, 10), (0, 10), (0, 60)]);
    assert_eq!(left, t[2..]);
}

#[test]
fn c23_a_task_that_waits_for_nothing_is_taken_out_with_the_stocks_untouched() {
    for wants in [[(0xff, 10), (0, 60), (0, 60)], [(0, 60), (0xff, 10), (0xff, 10)]] {
        let mut b = fixed_ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let (t, left) = serve(c, &wants);
        let want: Vec<_> = t.iter().zip(wants).filter(|(_, w)| w.0 == 0).map(|(&t, _)| t).collect();
        assert_eq!(left, want);
        assert!(t.iter().all(|&t| woken(c, t).is_none()));
        assert_eq!((STRAY.map(|at| c.rd32(at)), ECO.stock(c, 0)), ([1000; 2], 50));
    }
}

#[test]
fn every_computer_clan_has_its_own_economy() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    player(c, 3).set_controller(c, CONTROLLER_AI);
    stock_up(c, AI, 1, 2, 3);
    stock_up(c, 3, 4, 5, 6);
    let u: Unit = put(c, 1, 3, WORKER, 0x1010);
    squads::reset_all(c);
    scan_buildings(c);
    init_economy(c);
    let all = |c: &Ctx, clan: u32| [0, 1, 2].map(|k| AiEcon::at(clan).stock(c, k));
    assert_eq!((all(c, CLAN), all(c, 3)), ([1, 2, 3], [4, 5, 6]));
    assert_eq!(u.squad(c) as i32, AiClan::at(3).squad_11(c));
}
