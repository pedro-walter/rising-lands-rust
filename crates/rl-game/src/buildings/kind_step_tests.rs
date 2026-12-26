use super::area::occupied_centre;
use super::kind_step::step;
use super::test_world::*;
use crate::groups::List;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{
    BUILD_UNIT, Building, BuildingType, ClanList, LOOP_FLAGS, NOVA_FRAMES, RELOAD_DELAYS, TURRET_RANGE_BUILDINGS,
    TURRET_RANGE_UNITS, TYPE_18_COUNTS,
};
use crate::layout::map::{TERRAIN_MARKERS, VIEW_X, VIEW_Y};
use crate::layout::misc::BYTE_4DFB50;
use crate::layout::players::clan_entry;
use crate::layout::research::LAB_WORKERS;
use crate::layout::sprites::UNIT_PAIR_WORDS;
use crate::layout::trade::CLICK_FLAG;
use crate::layout::units::{LIST_OWNER, UnitStats, unit};
use crate::misc::util::direction_index;
use crate::port::{Ctx, Mem};

const AT: u16 = 0x2020;
const BARRACKS: u8 = 1;
const STORE: u8 = 3;
const CATAPULT: u8 = 0xa;
const CANNON: u8 = 0xb;

/// A building of `kind` with `workers` units of type 9 inside (slots 1..).
fn manned(ctx: &mut Ctx, kind: u8, workers: u16) -> Building {
    let h = house(ctx, 1, HUMAN, kind, AT);
    for slot in 1..=workers {
        member(ctx, h, slot, 9, AT);
    }
    h
}

fn run(ctx: &mut Ctx) {
    step(ctx, 1);
}

/// A building at progress 1 of making unit type 2: one tick adds to the progress.
fn making(ctx: &mut Ctx, kind: u8) -> Building {
    BuildingType::at(kind as u32).set_extent(ctx, 5);
    UnitStats::at(2).set_recruit_time(ctx, 100);
    let h = house(ctx, 1, HUMAN, kind, AT);
    h.set_tag(ctx, 2);
    h.set_training_active(ctx, 1);
    h.set_training_progress(ctx, 1);
    h
}

#[test]
fn the_producing_types_tick_only_when_staffed() {
    for kind in [1, 2, 0xd, 0xf, 0x10] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = making(&mut ctx, kind);
        run(&mut ctx);
        assert_eq!(h.training_progress(&ctx), 1, "kind {kind:#x}");
        member(&mut ctx, h, 1, 9, AT);
        run(&mut ctx);
        assert_eq!(h.training_progress(&ctx), 121, "kind {kind:#x}");
    }
}

#[test]
fn a_type_2_and_a_type_0x15_also_count_plain_units() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = making(&mut ctx, 2);
    member(&mut ctx, h, 1, 0, AT);
    run(&mut ctx);
    assert_eq!(h.training_progress(&ctx), 101);
    let h = making(&mut ctx, BARRACKS);
    member(&mut ctx, h, 1, 0, AT);
    run(&mut ctx);
    assert_eq!(h.training_progress(&ctx), 1);
}

#[test]
fn types_9_and_0x15_do_nothing() {
    for kind in [0, 9, 0x15] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = making(&mut ctx, kind);
        member(&mut ctx, h, 1, 9, AT);
        h.set_level_rising(&mut ctx, 1);
        run(&mut ctx);
        assert_eq!((h.training_progress(&ctx), h.level(&ctx)), (1, 0), "kind {kind:#x}");
    }
}

#[test]
fn a_manned_store_fills_to_15_while_rising_and_empties_otherwise() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = manned(&mut ctx, STORE, 0);
    h.set_level_rising(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!(h.level(&ctx), 0, "nobody there");
    member(&mut ctx, h, 1, 9, AT);
    h.set_level(&mut ctx, 14);
    run(&mut ctx);
    run(&mut ctx);
    assert_eq!(h.level(&ctx), 15);
    LOOP_FLAGS.set(&mut ctx, 1);
    h.set_level_rising(&mut ctx, 0);
    run(&mut ctx);
    assert_eq!(h.level(&ctx), 15);
    LOOP_FLAGS.set(&mut ctx, 0);
    run(&mut ctx);
    assert_eq!(h.level(&ctx), 14);
    h.set_level(&mut ctx, 0);
    run(&mut ctx);
    assert_eq!(h.level(&ctx), 0);
}

#[test]
fn a_type_4_makes_a_type_9_when_its_count_is_full() {
    for (bonus, need) in [(0u8, 5u16), (2, 3)] {
        let mut b = town();
        let mut ctx = b.ctx();
        clan_entry(HUMAN as u32, 9).set_b2(&mut ctx, bonus);
        let h = manned(&mut ctx, 4, 1);
        h.set_link(&mut ctx, need - 1);
        run(&mut ctx);
        assert_eq!((h.link(&ctx), unit(&ctx, 0).state(&ctx)), (need - 1, 0), "needs {need}");
        h.set_link(&mut ctx, need);
        run(&mut ctx);
        let u = unit(&ctx, 0);
        assert_eq!((h.link(&ctx), u.kind(&ctx), u.owner(&ctx), u.tile(&ctx), u.state(&ctx)), (0, 9, HUMAN, AT, 0xe));
        assert_eq!(entries(&mut ctx, list(h)), [(1, 1), (1, 0)]);
    }
}

#[test]
fn a_type_4_needs_a_worker_and_room() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = manned(&mut ctx, 4, 0);
    h.set_link(&mut ctx, 9);
    run(&mut ctx);
    assert_eq!(unit(&ctx, 0).state(&ctx), 0);
    crate::groups::reset(&mut ctx, List::from_address(list(h)), 1);
    member(&mut ctx, h, 1, 9, AT);
    run(&mut ctx);
    assert_eq!((unit(&ctx, 0).state(&ctx), h.link(&ctx)), (0, 9), "no room");
}

#[test]
fn types_5_and_0xe_move_their_charge_even_unstaffed() {
    for kind in [5, 0xe] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = making(&mut ctx, kind);
        h.set_level_rising(&mut ctx, 1);
        h.set_tag(&mut ctx, 0);
        run(&mut ctx);
        assert_eq!((h.level(&ctx), h.training_progress(&ctx)), (1, 1), "kind {kind:#x}");
    }
    // Staffed, a type 5 also ticks.
    let mut b = town();
    let mut ctx = b.ctx();
    let h = making(&mut ctx, 5);
    member(&mut ctx, h, 1, 9, AT);
    run(&mut ctx);
    assert_eq!(h.training_progress(&ctx), 121);
}

fn counters(ctx: &Ctx, h: Building) -> [u16; 4] {
    [h.field_7c(ctx), h.field_80(ctx), h.field_82(ctx), h.field_7e(ctx)]
}

fn set_counters(ctx: &mut Ctx, h: Building, [a, b, c, d]: [u16; 4]) {
    h.set_field_7c(ctx, a);
    h.set_field_80(ctx, b);
    h.set_field_82(ctx, c);
    h.set_field_7e(ctx, d);
}

#[test]
fn the_four_counters_of_a_type_6_wrap_at_their_limits() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = manned(&mut ctx, 6, 0);
    run(&mut ctx);
    assert_eq!(counters(&ctx, h), [0; 4], "unstaffed");
    member(&mut ctx, h, 1, 9, AT);
    set_counters(&mut ctx, h, [499, 0xf9, 0x167, 0x9f]);
    run(&mut ctx);
    assert_eq!(counters(&ctx, h), [500, 0xfa, 0x168, 0xa0]);
    run(&mut ctx);
    assert_eq!(counters(&ctx, h), [0; 4]);
}

#[test]
fn a_type_6_ticks_its_learning() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = manned(&mut ctx, 6, 1);
    h.set_training_active(&mut ctx, 1);
    h.set_training_progress(&mut ctx, 1);
    h.set_tag(&mut ctx, 1);
    BuildingType::at(6).set_extent(&mut ctx, 5);
    crate::layout::sections::IniSection::at(1).set_learning(&mut ctx, 100);
    run(&mut ctx);
    assert_eq!(h.training_progress(&ctx), 121);
}

#[test]
fn the_workers_of_a_type_7_count_for_research() {
    let mut b = town();
    let mut ctx = b.ctx();
    manned(&mut ctx, 7, 3);
    LAB_WORKERS.set(&mut ctx, HUMAN as u32, 2);
    run(&mut ctx);
    assert_eq!(LAB_WORKERS.get(&ctx, HUMAN as u32), 5);
}

#[test]
fn a_type_8_charges_trains_the_next_unit_and_takes_a_trade_slot() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = manned(&mut ctx, 8, 0);
    crate::trade::clear_slots(&mut ctx);
    h.set_level_rising(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!((h.level(&ctx), crate::trade::first_slot(&mut ctx, HUMAN)), (0, 0xffff));
    member(&mut ctx, h, 1, 9, AT);
    member(&mut ctx, h, 2, 0, AT);
    run(&mut ctx);
    assert_eq!(h.level(&ctx), 1);
    assert_eq!((h.training_active(&ctx), h.target2(&ctx), h.field_7e(&ctx)), (1, 2, 0x80));
    assert_eq!(crate::trade::first_slot(&mut ctx, HUMAN), 1);
}

#[test]
fn a_busy_type_8_does_not_pick_another_unit() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = manned(&mut ctx, 8, 1);
    member(&mut ctx, h, 2, 0, AT);
    h.set_training_active(&mut ctx, 1);
    h.set_field_7e(&mut ctx, 5);
    run(&mut ctx);
    assert_eq!((h.field_7e(&ctx), h.target2(&ctx)), (5, NONE));
}

const MARKER: u8 = 0xfd;

/// Fix C51: in a network game a click on a gate goes to every machine with the player's command, and only there.
#[test]
fn in_a_network_game_a_gate_turns_by_the_players_command() {
    use super::kind_step::{clicked_gate, turn_gate};
    use crate::layout::misc::SELECTION_BYTE;
    use crate::rules::Profile;
    for (network, profile, by_click) in
        [(1, Profile::Fixed, false), (0, Profile::Fixed, true), (1, Profile::Original, true)]
    {
        let mut b = town();
        b.rules = profile.into();
        let mut ctx = b.ctx();
        let (_, origin, along) = terrain(&mut ctx, 0);
        SELECTION_BYTE.set(&mut ctx, network);
        run(&mut ctx);
        assert_eq!(origin.level(&ctx) == 1 && along.level(&ctx) == 1, by_click, "{network} {profile:?}");
    }
    let mut b = town();
    let mut ctx = b.ctx();
    let (_, origin, along) = terrain(&mut ctx, 0);
    assert_eq!(clicked_gate(&mut ctx, HUMAN), Some(0));
    assert_eq!(clicked_gate(&mut ctx, HUMAN + 1), None, "another clan's");
    CLICK_FLAG.set(&mut ctx, 0);
    assert_eq!(clicked_gate(&mut ctx, HUMAN), None);
    // What comes over the network may name anything.
    turn_gate(&mut ctx, 0, HUMAN);
    turn_gate(&mut ctx, 0xfff0, HUMAN);
    assert_eq!(origin.level(&ctx), 0, "no gate");
    origin.set_kind(&mut ctx, 0xc);
    turn_gate(&mut ctx, 0, HUMAN + 1);
    assert_eq!(origin.level(&ctx), 0, "not his");
    for (level, after) in [(0, 1), (0x1f, 0x20), (0xf, 0x10), (5, 5)] {
        origin.set_level(&mut ctx, level);
        along.set_level(&mut ctx, level);
        turn_gate(&mut ctx, 0, HUMAN);
        assert_eq!(origin.level(&ctx), after, "from {level:#x}");
    }
}

/// A type 0xc (building 1), and building 0 on the tile at the view origin, which starts a run of
/// three marked tiles with a building on the next one.
fn terrain(ctx: &mut Ctx, level: u8) -> (Building, Building, Building) {
    TERRAIN_MARKERS.set(ctx, 1, MARKER);
    VIEW_X.set(ctx, 4);
    VIEW_Y.set(ctx, 2);
    let origin = house(ctx, 0, HUMAN, BARRACKS, 0x0204);
    origin.set_state(ctx, 5);
    origin.set_level(ctx, level);
    let along = house(ctx, 2, HUMAN, BARRACKS, 0x0205);
    stand(ctx, 0, 0x0204);
    ctx.wr16(crate::layout::map::TILE_OCCUPANT_PTR.get(ctx) + 0x0205 * 2, 0x8000 | 2 << 5);
    for t in [0x0204, 0x0205] {
        set_class(ctx, t, MARKER, 0);
    }
    let h = house(ctx, 1, HUMAN, 0xc, AT);
    CLICK_FLAG.set(ctx, 1);
    (h, origin, along)
}

#[test]
fn a_click_scans_the_terrain_from_the_building_at_the_view_origin() {
    for (level, raised) in [(0, true), (0x1f, true), (1, false)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (_, origin, along) = terrain(&mut ctx, level);
        run(&mut ctx);
        let want = if raised { (level.wrapping_add(1), 1) } else { (level, 0) };
        assert_eq!((origin.level(&ctx), along.level(&ctx)), want, "level {level}");
        assert_eq!(BYTE_4DFB50.get(&ctx), 1);
    }
}

#[test]
fn a_run_count_at_level_0xf_raises_the_run() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (_, origin, _) = terrain(&mut ctx, 0xf);
    run(&mut ctx);
    assert!(origin.level(&ctx) > 0xf);
}

#[test]
fn the_terrain_is_scanned_once_per_pass_and_only_on_a_click() {
    for (click, done) in [(0, 0), (1, 1)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (_, origin, along) = terrain(&mut ctx, 0);
        CLICK_FLAG.set(&mut ctx, click);
        BYTE_4DFB50.set(&mut ctx, done);
        run(&mut ctx);
        assert_eq!((origin.level(&ctx), along.level(&ctx)), (0, 0));
    }
}

#[test]
fn a_type_0xc_cycles_to_0xf_and_back_opening_and_closing_its_tile() {
    use crate::layout::map::TILE_OCCUPANT_PTR;
    let occupant = |ctx: &Ctx| ctx.rd16(TILE_OCCUPANT_PTR.get(ctx) + AT as u32 * 2);
    let mut b = town();
    let mut ctx = b.ctx();
    wall_types(&mut ctx);
    let h = house(&mut ctx, 1, HUMAN, 0xc, AT);
    stand(&mut ctx, 1, AT);
    block(&mut ctx, AT);
    for level in [0, 0xf, 0x1f] {
        h.set_level(&mut ctx, level);
        run(&mut ctx);
        assert_eq!(h.level(&ctx), level, "resting");
    }
    h.set_level(&mut ctx, 0xd);
    run(&mut ctx);
    assert_eq!((h.level(&ctx), is_blocked(&ctx, AT), occupant(&ctx)), (0xe, true, 0x8020));
    run(&mut ctx);
    assert_eq!((h.level(&ctx), is_blocked(&ctx, AT)), (0xf, false));
    assert_eq!(occupant(&ctx), 0, "what was there before the building");
    h.set_level(&mut ctx, 0x1e);
    run(&mut ctx);
    assert_eq!((h.level(&ctx), is_blocked(&ctx, AT), occupant(&ctx)), (0, true, 0x8020));
}

#[test]
fn a_type_0x11_tends_the_type_4_units_near_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = manned(&mut ctx, 0x11, 0);
    put(&mut ctx, 5, HUMAN, 4, AT + 4);
    TICK_COUNTER.set(&mut ctx, 60);
    h.set_target(&mut ctx, 5);
    run(&mut ctx);
    assert_eq!((h.target(&ctx), unit(&ctx, 5).byte_da(&ctx)), (0xffff, 1));
}

#[test]
fn a_type_0x13_feeds_its_units_when_staffed() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = manned(&mut ctx, 0x13, 0);
    UnitStats::at(0).set_max_health(&mut ctx, 100);
    let u = member(&mut ctx, h, 5, 0, AT);
    stock_up(&mut ctx, HUMAN, 10, 0, 0);
    TICK_COUNTER.set(&mut ctx, 75);
    run(&mut ctx);
    assert_eq!(u.health(&ctx), 0);
    member(&mut ctx, h, 1, 9, AT);
    run(&mut ctx);
    assert_eq!(u.health(&ctx), 1);
}

fn offer() -> u32 {
    ClanList::BASE + 0x750
}

#[test]
fn a_type_0x12_ticks_or_trains_and_keeps_its_offer_by_the_count() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = making(&mut ctx, 0x12);
    UnitStats::at(2).set_recruit_time(&mut ctx, 100);
    crate::groups::reset(&mut ctx, List::from_address(offer()), 1);
    TYPE_18_COUNTS.set(&mut ctx, 0, 2);
    ctx.wr16(UNIT_PAIR_WORDS + 0x20, 1);
    run(&mut ctx);
    assert_eq!((h.training_progress(&ctx), entries(&mut ctx, offer())), (1, vec![]), "unstaffed");
    member(&mut ctx, h, 1, 9, AT);
    run(&mut ctx);
    assert_eq!(h.training_progress(&ctx), 121);
    assert_eq!(entries(&mut ctx, offer()), [(6, 0x10)]);
    run(&mut ctx);
    assert_eq!(entries(&mut ctx, offer()), [(6, 0x10)], "added once");
    // With the queue set it trains instead.
    h.set_queue(&mut ctx, 1);
    h.set_tag(&mut ctx, 0xb);
    h.set_level(&mut ctx, 7);
    h.set_level_rising(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!((h.field_82(&ctx) as i16, h.training_progress(&ctx)), (-4, 241));
    // As many buildings as units: left as it is, then taken off with fewer.
    ctx.wr16(UNIT_PAIR_WORDS + 0x20, 2);
    crate::groups::reset(&mut ctx, List::from_address(offer()), 1);
    crate::groups::add(&mut ctx, List::from_address(offer()), 6, 0x10);
    h.set_training_active(&mut ctx, 0);
    run(&mut ctx);
    assert_eq!(entries(&mut ctx, offer()), []);
}

/// A type 0x14 of build time 30, its stock payments not due.
fn nova(ctx: &mut Ctx) -> Building {
    NOVA_FRAMES.set(ctx, 1000);
    BUILD_UNIT.set(ctx, 100);
    BuildingType::at(0x14).set_build_time(ctx, 0x28);
    manned(ctx, 0x14, 1)
}

fn ready() -> u32 {
    ClanList::BASE + 0x820
}

#[test]
fn a_type_0x14_starts_its_construction_once() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = nova(&mut ctx);
    run(&mut ctx);
    assert_eq!((h.field_104(&ctx), h.amount(&ctx)), (0, 0));
    h.set_level_rising(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!((h.field_104(&ctx), h.amount(&ctx)), (1, 1));
    h.set_amount(&mut ctx, 7);
    run(&mut ctx);
    assert_eq!((h.field_104(&ctx), h.amount(&ctx)), (1, 7));
}

#[test]
fn a_type_0x14_counts_down_in_steps_of_20_to_its_build_time() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = nova(&mut ctx);
    crate::groups::reset(&mut ctx, List::from_address(ready()), 1);
    run(&mut ctx);
    assert_eq!((h.field_80(&ctx), h.field_82(&ctx)), (0x14, 0x14));
    run(&mut ctx);
    assert_eq!((h.field_80(&ctx), h.field_82(&ctx)), (0x13, 0x14));
    h.set_field_80(&mut ctx, 0);
    run(&mut ctx);
    assert_eq!((h.field_80(&ctx), h.field_82(&ctx)), (0x14, 0x28));
    assert_eq!((entries(&mut ctx, ready()), h.level_rising(&ctx)), (vec![], 0));
    h.set_field_80(&mut ctx, 0);
    run(&mut ctx);
    assert_eq!(entries(&mut ctx, ready()), [(6, 4), (4, 4)]);
    assert_eq!((h.field_82(&ctx), h.level_rising(&ctx)), (0x28, 1));
}

#[test]
fn an_unstaffed_type_0x14_does_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = nova(&mut ctx);
    crate::groups::reset(&mut ctx, List::from_address(list(h)), 8);
    h.set_level_rising(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!((h.field_104(&ctx), h.field_80(&ctx), h.field_82(&ctx)), (0, 0, 0));
}

// Turrets.

/// A manned turret facing 1, ticking on an odd tick (no turn) that is no search tick.
fn turret(ctx: &mut Ctx, kind: u8) -> Building {
    RELOAD_DELAYS.set(ctx, 0, 11);
    RELOAD_DELAYS.set(ctx, 1, 7);
    TURRET_RANGE_UNITS.set(ctx, 6);
    TURRET_RANGE_BUILDINGS.set(ctx, 6);
    let h = manned(ctx, kind, 1);
    h.set_field_8a(ctx, 1);
    h.set_field_8b(ctx, 1);
    TICK_COUNTER.set(ctx, 1);
    h
}

/// An enemy unit in slot 3, marked on `tile`.
fn enemy(ctx: &mut Ctx, tile: u16) {
    fighter(ctx, 3, OTHER, 0, tile);
}

#[test]
fn an_unmanned_turret_does_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = turret(&mut ctx, CANNON);
    crate::groups::reset(&mut ctx, List::from_address(list(h)), 8);
    h.set_level(&mut ctx, 2);
    h.set_target(&mut ctx, 3);
    run(&mut ctx);
    assert_eq!((h.level(&ctx), h.target(&ctx)), (2, 3));
}

#[test]
fn a_turret_without_a_near_target_looks_for_one_every_32_ticks() {
    for kind in [CATAPULT, CANNON] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = turret(&mut ctx, kind);
        h.set_level(&mut ctx, 2);
        h.set_training_active(&mut ctx, 1);
        h.set_link(&mut ctx, 5);
        enemy(&mut ctx, AT + 4);
        // Tick 15 and building 1: only 16 of the 32.
        TICK_COUNTER.set(&mut ctx, 15);
        run(&mut ctx);
        assert_eq!((h.target(&ctx), h.level(&ctx), h.training_active(&ctx), h.link(&ctx)), (NONE, 0, 0, 0));
        // Tick 31 and building 1.
        TICK_COUNTER.set(&mut ctx, 31);
        run(&mut ctx);
        assert_eq!((h.target(&ctx), h.tag(&ctx), h.target2(&ctx)), (3, 1, 0), "kind {kind:#x}");
        assert_eq!(h.training_active(&ctx), 1);
    }
}

#[test]
fn a_turret_takes_a_threatening_building_when_no_unit_is_near() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = turret(&mut ctx, CANNON);
    let t = house(&mut ctx, 2, OTHER, BARRACKS, AT + 4);
    // Its worker stands out of range.
    member(&mut ctx, t, 5, 9, AT + 0x1010);
    TICK_COUNTER.set(&mut ctx, 31);
    h.set_target2(&mut ctx, 9);
    run(&mut ctx);
    assert_eq!((h.target(&ctx), h.tag(&ctx), h.target2(&ctx)), (2, 3, 0));
}

#[test]
fn an_idle_turret_now_and_then_picks_a_random_aim() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = turret(&mut ctx, CANNON);
    next_random(&mut ctx, |r| r % 100 == 0);
    let mut seed = ctx.state().rng.seed;
    crate::rng::step(&mut seed);
    let want = (crate::rng::step(&mut seed) as u8 & 0x1f) + 1;
    run(&mut ctx);
    assert_eq!(h.field_8b(&ctx), want);
    // Not while it is still turning.
    next_random(&mut ctx, |r| r % 100 == 0);
    h.set_field_8b(&mut ctx, 9);
    run(&mut ctx);
    assert_eq!(h.field_8b(&ctx), 9);
    next_random(&mut ctx, |r| r % 100 == 1);
    h.set_field_8b(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!(h.field_8b(&ctx), 1);
}

#[test]
fn the_catapults_arm_rises_one_step_every_5_ticks() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = turret(&mut ctx, CATAPULT);
    enemy(&mut ctx, AT + 4);
    h.set_target(&mut ctx, 3);
    h.set_tag(&mut ctx, 1);
    h.set_field_8a(&mut ctx, 9);
    for (tick, level, after) in [(9, 1, 1), (15, 1, 2), (15, 2, 3), (15, 3, 0), (15, 0, 0), (15, 4, 0), (15, 5, 5)] {
        TICK_COUNTER.set(&mut ctx, tick);
        h.set_level(&mut ctx, level);
        run(&mut ctx);
        assert_eq!(h.level(&ctx), after, "from {level} at tick {tick}");
    }
}

#[test]
fn a_turret_aims_at_its_unit_from_the_catapults_row_above() {
    for (kind, own_row) in [(CANNON, 0x20), (CATAPULT, 0x1f)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = turret(&mut ctx, kind);
        enemy(&mut ctx, AT + 4);
        h.set_target(&mut ctx, 3);
        h.set_tag(&mut ctx, 1);
        let want = direction_index(&mut ctx, 0x20, own_row, 0x24, 0x20, 0x20) as u8;
        run(&mut ctx);
        assert_eq!(h.field_8b(&ctx), want, "kind {kind:#x}");
        assert_eq!(h.training_active(&ctx), 1);
    }
}

#[test]
fn a_turret_aims_at_the_middle_of_its_building_target() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = turret(&mut ctx, CANNON);
    // Half the 2 by 2 footprint from the corner: column 0x25, row 0x23.
    house(&mut ctx, 2, OTHER, BARRACKS, AT + 0x204);
    h.set_target(&mut ctx, 2);
    h.set_tag(&mut ctx, 3);
    let want = direction_index(&mut ctx, 0x20, 0x20, 0x25, 0x23, 0x20) as u8;
    run(&mut ctx);
    assert_eq!(h.field_8b(&ctx), want);
}

/// The turret turned onto the unit in slot 3, on a reload tick.
fn loaded(ctx: &mut Ctx, kind: u8) -> Building {
    let h = turret(ctx, kind);
    enemy(ctx, AT + 4);
    h.set_target(ctx, 3);
    h.set_tag(ctx, 1);
    let row = if kind == CATAPULT { 0x1f } else { 0x20 };
    let aim = direction_index(ctx, 0x20, row, 0x24, 0x20, 0x20) as u8;
    h.set_field_8a(ctx, aim);
    TICK_COUNTER.set(ctx, if kind == CATAPULT { 21 } else { 33 });
    h
}

#[test]
fn a_loaded_turret_on_target_fires() {
    for (kind, effect) in [(CANNON, 0x14), (CATAPULT, 0x15)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = loaded(&mut ctx, kind);
        cover_with_fog(&mut ctx, OTHER);
        run(&mut ctx);
        assert_eq!((h.link(&ctx), h.level(&ctx)), (0x64, 1), "kind {kind:#x}");
        let fired = shots(&mut ctx);
        assert_eq!(fired.len(), 1);
        assert_eq!((fired[0].kind, fired[0].from, fired[0].to), (effect, AT, AT + 4));
        assert_eq!(fired[0].hit, (3, 1, 0, 0));
        assert!(revealed_to(&ctx, OTHER, AT) > 0, "the shot shows the turret to its target");
        let sound = ((kind as u32) << 16) | 0x2300;
        assert_eq!(building_sound(&ctx, h).map(|s| s.0), Some(sound));
    }
}

#[test]
fn a_shot_at_a_building_goes_to_its_middle_and_is_silent_for_other_clans() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = turret(&mut ctx, CANNON);
    house(&mut ctx, 2, OTHER, BARRACKS, AT + 4);
    h.set_target(&mut ctx, 2);
    h.set_tag(&mut ctx, 3);
    let aim = direction_index(&mut ctx, 0x20, 0x20, 0x25, 0x21, 0x20) as u8;
    h.set_field_8a(&mut ctx, aim);
    TICK_COUNTER.set(&mut ctx, 33);
    LIST_OWNER.set(&mut ctx, OTHER);
    let middle = occupied_centre(&mut ctx, 2) as u16;
    run(&mut ctx);
    let fired = shots(&mut ctx);
    assert_eq!(fired.iter().map(|s| (s.from, s.to)).collect::<Vec<_>>(), [(AT, middle)]);
    assert_eq!(building_sound(&ctx, h), None);
}

#[test]
fn a_turret_off_target_or_off_the_beat_does_not_fire() {
    for (tick, off) in [(32, false), (33, true)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = loaded(&mut ctx, CANNON);
        if off {
            let aim = h.field_8a(&ctx);
            h.set_field_8a(&mut ctx, aim % 0x20 + 1);
        }
        TICK_COUNTER.set(&mut ctx, tick);
        h.set_link(&mut ctx, 5);
        h.set_level(&mut ctx, 2);
        run(&mut ctx);
        assert_eq!(shots(&mut ctx), []);
        assert_eq!((h.link(&ctx), h.level(&ctx)), (4, 0), "cooling down");
    }
}

#[test]
fn a_cooled_turret_stays_at_zero_and_the_catapult_keeps_its_level() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = loaded(&mut ctx, CATAPULT);
    TICK_COUNTER.set(&mut ctx, 22);
    for (link, after) in [(0, 0), (NONE, NONE), (3, 2)] {
        h.set_link(&mut ctx, link);
        h.set_level(&mut ctx, 2);
        run(&mut ctx);
        assert_eq!((h.link(&ctx), h.level(&ctx)), (after, 2));
    }
}

#[test]
fn a_target_that_is_gone_is_dropped() {
    for kind in [CATAPULT, CANNON] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = loaded(&mut ctx, kind);
        // Still near, but its state is 4: no longer active.
        unit(&ctx, 3).set_state(&mut ctx, 4);
        h.set_level(&mut ctx, 2);
        run(&mut ctx);
        assert_eq!((h.target(&ctx), h.training_active(&ctx)), (NONE, 0));
    }
}

#[test]
fn the_turret_turns_the_short_way_every_other_tick() {
    for (at, want, next) in [(1, 5, 2), (5, 1, 4), (1, 30, 0x20), (30, 1, 31), (0x20, 2, 1), (1, 17, 0x20), (17, 1, 16)]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = turret(&mut ctx, CANNON);
        h.set_field_8a(&mut ctx, at);
        h.set_field_8b(&mut ctx, want);
        next_random(&mut ctx, |r| r % 100 == 1);
        run(&mut ctx);
        assert_eq!(h.field_8a(&ctx), at, "odd tick");
        TICK_COUNTER.set(&mut ctx, 2);
        next_random(&mut ctx, |r| r % 100 == 1);
        run(&mut ctx);
        assert_eq!(h.field_8a(&ctx), next, "from {at} to {want}");
    }
}
