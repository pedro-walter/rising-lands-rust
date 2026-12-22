use super::test_world::*;
use super::unit_step::step;
use crate::layout::TICK_COUNTER;
use crate::layout::economy::{FOOD, stock};
use crate::layout::map::{Footprint, TILE_AUX_PTR};
use crate::layout::players::{GrudgeEvent, STEAL_COUNTER, clan_entry, player};
use crate::layout::ranking::CLAN_RECORDS;
use crate::layout::research::{MILITARY, ResearchState};
use crate::layout::sections::IniSection;
use crate::layout::units::{SELECTED_UNIT, Unit, UnitStats};
use crate::port::{Ctx, Mem};

const SLOT: u16 = 1;
/// Another unit: a target, a leader, a patient.
const MATE: u16 = 2;
const HERE: u16 = 0x1010;
const FAR: u16 = 0x3030;
const HOUSE: u16 = 3;
const OTHER_HOUSE: u16 = 4;

const FARMER: u8 = 5;
const MINER: u8 = 7;
/// A type that only fights and walks.
const SOLDIER: u8 = 0;
/// A vehicle without a turret, one with.
const TRUCK: u8 = 0xb;
const TANK: u8 = 0xc;
const FLYER: u8 = 0x10;
const AGENT: u8 = 0x11;

/// The volume of a sound at [`HERE`] with the view at the top left, for a unit on no list.
const LOUDNESS: u32 = 0x32;

/// A selected human unit at [`HERE`] in state `state`.
fn unit_in(ctx: &mut Ctx, kind: u8, state: u8) -> Unit {
    let u = put(ctx, SLOT, HUMAN, kind, HERE);
    u.set_state(ctx, state);
    SELECTED_UNIT.set(ctx, SLOT);
    u
}

fn run(ctx: &mut Ctx) {
    step(ctx, SLOT as u32, 0, 0);
}

/// The unit was sent to `tile` as a plain walk (state 2) and dropped its targets.
fn sent_to(ctx: &Ctx, u: Unit, tile: u16) -> bool {
    (u.state(ctx), u.tile_7e(ctx), u.order_target(ctx), u.target(ctx)) == (2, tile, NONE, NONE)
}

// The common part.

#[test]
fn an_empty_slot_is_left_alone() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, FLYER, 0);
    u.set_frame_ticks(&mut ctx, 4);
    u.set_frame_delay(&mut ctx, 5);
    u.set_frames(&mut ctx, 5);
    u.set_reload_ticks(&mut ctx, 7);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.frame_ticks(&ctx), u.reload_ticks(&ctx)), (0, 4, 7));
}

#[test]
fn a_playing_sound_follows_the_view() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, SOLDIER, 6);
    play(&mut ctx, u, 0);
    u.set_sound_flag(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (Some((0, LOUDNESS)), 1));
    // Out of earshot it ends, and with no sound the flag is dropped on the next tick.
    u.set_tile(&mut ctx, FAR);
    run(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (None, 1));
    run(&mut ctx);
    assert_eq!(u.sound_flag(&ctx), 0);
}

#[test]
fn a_flyer_counts_its_frames_whatever_it_does() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, FLYER, 7);
    u.set_frame_delay(&mut ctx, 2);
    u.set_frames(&mut ctx, 3);
    u.set_frame(&mut ctx, 1);
    let mut seen = vec![];
    for _ in 0..4 {
        run(&mut ctx);
        seen.push((u.frame(&ctx), u.frame_ticks(&ctx)));
    }
    assert_eq!(seen, [(1, 1), (2, 0), (2, 1), (0, 0)]);
}

#[test]
fn the_reload_counter_stops_at_the_reload_time_less_the_clan_bonus() {
    let mut b = world();
    let mut ctx = b.ctx();
    clan_entry(HUMAN as u32, SOLDIER as u32).set_w4(&mut ctx, 30);
    let u = unit_in(&mut ctx, SOLDIER, 7);
    u.set_reload_ticks(&mut ctx, 69);
    run(&mut ctx);
    assert_eq!(u.reload_ticks(&ctx), 70);
    run(&mut ctx);
    assert_eq!(u.reload_ticks(&ctx), 70);
}

#[test]
fn a_vehicle_that_arrived_stops_its_engine_sound() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, target, flag, stops) in [
        (TRUCK, HERE, 1, true),
        (0xf, HERE, 1, true),
        (TRUCK, FAR, 1, false),
        (TRUCK, HERE, 0, false),
        (SOLDIER, HERE, 1, false),
    ] {
        let u = unit_in(&mut ctx, kind, 7);
        u.set_tile_7e(&mut ctx, target);
        play(&mut ctx, u, 0x800);
        u.set_sound_flag(&mut ctx, flag);
        run(&mut ctx);
        assert_eq!(sound_of(&ctx, u).is_none(), stops, "type {kind:#x} to {target:#x}, flag {flag}");
    }
}

#[test]
fn a_flyer_hums_where_the_player_sees_it() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, FLYER, 7);
    run(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (Some((0x800, LOUDNESS)), 1));
    hide(&mut ctx, HERE);
    let u = unit_in(&mut ctx, FLYER, 7);
    run(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (None, 1));
}

/// A hostile unit three tiles away, marked on the map.
fn enemy(ctx: &mut Ctx) -> Unit {
    let e = put(ctx, MATE, OTHER, SOLDIER, HERE + 3);
    crate::units::footprint::occupy(ctx, MATE as u32, HERE as u32 + 3, 0, 0, 0, 0, 0);
    e
}

/// Whether a unit of this type and state, which sees four tiles, starts an attack on its own at
/// tick `tick`.
fn attacks(ctx: &mut Ctx, kind: u8, state: u8, tick: u32, prepare: impl Fn(&mut Ctx, Unit)) -> bool {
    TICK_COUNTER.set(ctx, tick);
    let u = unit_in(ctx, kind, state);
    u.set_range(ctx, 4);
    prepare(ctx, u);
    run(ctx);
    let on_it = (u.target_mode(ctx), u.target(ctx)) == (1, MATE);
    assert!(!on_it || u.state(ctx) == 1);
    on_it
}

#[test]
fn an_idle_fighter_attacks_what_it_sees_every_32_ticks() {
    let mut b = world();
    let mut ctx = b.ctx();
    enemy(&mut ctx);
    let ready = |_: &mut Ctx, _: Unit| {};
    // The slot shifts the tick.
    assert!(attacks(&mut ctx, SOLDIER, 7, 31, ready));
    assert!(attacks(&mut ctx, SOLDIER, 7, 63, ready));
    assert!(!attacks(&mut ctx, SOLDIER, 7, 32, ready));
    assert!(!attacks(&mut ctx, SOLDIER, 7, 31, |ctx, u| u.set_range(ctx, 2)), "out of its range");
    assert!(!attacks(&mut ctx, SOLDIER, 6, 31, ready), "not idle");
    assert!(!attacks(&mut ctx, SOLDIER, 0xe, 31, ready), "inside something");
    assert!(!attacks(&mut ctx, SOLDIER, 0x13, 31, ready), "on its way to a meal");
    assert!(!attacks(&mut ctx, SOLDIER, 1, 31, ready), "already attacking");
    assert!(!attacks(&mut ctx, FARMER, 7, 31, ready), "not a fighter");
    assert!(!attacks(&mut ctx, SOLDIER, 7, 31, |ctx, u| u.set_owner(ctx, NOBODY)));
}

#[test]
fn a_flyer_attacks_on_its_own_only_when_armed() {
    let mut b = world();
    let mut ctx = b.ctx();
    enemy(&mut ctx);
    assert!(!attacks(&mut ctx, FLYER, 7, 31, |ctx, u| u.set_byte_da(ctx, 0)));
    assert!(attacks(&mut ctx, FLYER, 7, 31, |ctx, u| u.set_byte_da(ctx, 1)));
}

#[test]
fn an_ai_unit_reports_a_target_to_its_squad() {
    let mut b = world();
    let mut ctx = b.ctx();
    enemy(&mut ctx);
    TICK_COUNTER.set(&mut ctx, 31);
    let u = unit_in(&mut ctx, SOLDIER, 6);
    u.set_owner(&mut ctx, AI);
    u.set_range(&mut ctx, 4);
    ai_squad(&mut ctx, u, 0x49);
    run(&mut ctx);
    assert_eq!((u.tile_7e(&ctx), u.target(&ctx)), (MATE, NONE), "told of the target, no attack yet");
}

#[test]
fn a_timed_unit_vanishes_when_its_time_is_up() {
    let mut b = world();
    let mut ctx = b.ctx();
    IniSection::at(2).set_duration(&mut ctx, 10);
    let u = unit_in(&mut ctx, SOLDIER, 7);
    u.set_flags_dc(&mut ctx, 4);
    u.set_word_9a(&mut ctx, 2);
    TICK_COUNTER.set(&mut ctx, 9);
    run(&mut ctx);
    assert_eq!((u.word_9a(&ctx), occupant(&ctx, HERE)), (2, Some(SLOT)));
    assert_eq!(u.hunger(&ctx), 0, "it does not get hungry");
    TICK_COUNTER.set(&mut ctx, 10);
    run(&mut ctx);
    assert_eq!((u.word_9a(&ctx), u.state(&ctx)), (1, 7));
    TICK_COUNTER.set(&mut ctx, 20);
    run(&mut ctx);
    assert_eq!((u.word_9a(&ctx), u.state(&ctx), occupant(&ctx, HERE)), (0, 0, None));
}

#[test]
fn walkers_get_hungry_and_starve() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, hungry) in [(SOLDIER, 1), (0xa, 1), (0x19, 1), (TRUCK, 0), (0x12, 0)] {
        let u = unit_in(&mut ctx, kind, 7);
        run(&mut ctx);
        assert_eq!(u.hunger(&ctx), hungry, "type {kind:#x}");
    }
    let u = unit_in(&mut ctx, SOLDIER, 7);
    u.set_rations(&mut ctx, 0);
    u.set_hunger(&mut ctx, 999);
    u.set_word_9a(&mut ctx, 0x14);
    run(&mut ctx);
    // Dead, and done for this tick: the death animation starts with the next one.
    assert_eq!((u.state(&ctx), u.word_9a(&ctx), u.word_c2(&ctx)), (4, 0, 0));
}

#[test]
fn a_walker_out_of_food_heads_for_food_on_the_ground() {
    let mut b = world();
    let mut ctx = b.ctx();
    set_class(&mut ctx, HERE + 3, 0x43, 1);
    let hungry = |ctx: &mut Ctx, prepare: &dyn Fn(&mut Ctx, Unit)| {
        let u = unit_in(ctx, SOLDIER, 7);
        u.set_rations(ctx, 0);
        prepare(ctx, u);
        run(ctx);
        (u.state(ctx), u.order(ctx), u.tile_7e(ctx)) == (0x13, 7, HERE + 3)
    };
    assert!(hungry(&mut ctx, &|_, _| {}));
    assert!(!hungry(&mut ctx, &|ctx, u| u.set_rations(ctx, 1)));
    assert!(!hungry(&mut ctx, &|ctx, u| u.set_on_map(ctx, 0)));
    assert!(!hungry(&mut ctx, &|ctx, u| u.set_offset_x(ctx, 1)), "between two tiles");
    assert!(!hungry(&mut ctx, &|ctx, u| u.set_offset_y(ctx, 1)), "between two tiles");
}

#[test]
fn the_squad_of_a_hungry_ai_unit_decides() {
    let mut b = world();
    let mut ctx = b.ctx();
    set_class(&mut ctx, HERE + 3, 0x43, 1);
    let u = unit_in(&mut ctx, SOLDIER, 7);
    u.set_owner(&mut ctx, AI);
    u.set_rations(&mut ctx, 0);
    ai_squad(&mut ctx, u, 0x4b);
    run(&mut ctx);
    // The handler ran (with argument 0) instead of the walk to the food.
    assert_eq!((u.state(&ctx), u.tile_7e(&ctx)), (7, 0));
}

fn set_agent_record(ctx: &mut Ctx, count: u16, home: u16) {
    ctx.wr16(CLAN_RECORDS, count);
    ctx.wr16(CLAN_RECORDS + 4, SLOT);
    ctx.wr16(CLAN_RECORDS + 6, home);
}

#[test]
fn an_agent_without_followers_goes_home_and_leaves() {
    let mut b = world();
    let mut ctx = b.ctx();
    // On its way: a plain walk to the clan's tile.
    set_agent_record(&mut ctx, 0, FAR);
    let u = unit_in(&mut ctx, AGENT, 7);
    run(&mut ctx);
    assert!(sent_to(&ctx, u, FAR));
    assert_eq!((u.on_map(&ctx), ctx.rd16(CLAN_RECORDS + 4)), (1, SLOT));
    // There.
    for (home, at) in [(HERE, HERE), (FAR, 0x0010)] {
        set_agent_record(&mut ctx, 0, home);
        let u = unit_in(&mut ctx, AGENT, 7);
        u.set_tile_7c(&mut ctx, at);
        run(&mut ctx);
        assert_eq!((u.state(&ctx), u.on_map(&ctx)), (0, 0), "at {at:#x} (the top row counts as home)");
        assert_eq!((ctx.rd16(CLAN_RECORDS + 4), SELECTED_UNIT.get(&ctx)), (NONE, NONE));
    }
    // With followers it stays.
    set_agent_record(&mut ctx, 1, HERE);
    let u = unit_in(&mut ctx, AGENT, 7);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.on_map(&ctx)), (7, 1));
}

#[test]
fn a_unit_on_the_map_marks_its_tiles_every_tick() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, SOLDIER, 7);
    u.set_on_map(&mut ctx, 0);
    run(&mut ctx);
    assert_eq!(occupant(&ctx, HERE), None);
    u.set_on_map(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!(occupant(&ctx, HERE), Some(SLOT));
}

#[test]
fn a_paralysed_unit_skips_its_state_until_the_countdown_ends() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, SOLDIER, 6);
    u.set_flags_dc(&mut ctx, 0b1010);
    u.set_countdown_e4(&mut ctx, 2);
    u.set_countdown_ec(&mut ctx, 2);
    run(&mut ctx);
    assert_eq!((u.countdown_e4(&ctx), u.flags_dc(&ctx), u.state(&ctx)), (1, 0b1010, 6));
    run(&mut ctx);
    assert_eq!((u.countdown_e4(&ctx), u.flags_dc(&ctx), u.state(&ctx)), (0, 0b1000, 6));
    // The other countdown waited; it does not hold the unit.
    assert_eq!(u.countdown_ec(&ctx), 2);
    run(&mut ctx);
    assert_eq!((u.countdown_ec(&ctx), u.flags_dc(&ctx), u.state(&ctx)), (1, 0b1000, 7));
    run(&mut ctx);
    assert_eq!((u.countdown_ec(&ctx), u.flags_dc(&ctx)), (0, 0));
}

#[test]
fn turrets_turn_in_every_state() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, facing) in [(TANK, 6), (0xf, 6), (TRUCK, 5)] {
        let u = unit_in(&mut ctx, kind, 7);
        u.set_turn_delay(&mut ctx, 1);
        u.set_byte_94(&mut ctx, 5);
        u.set_byte_da(&mut ctx, 9);
        run(&mut ctx);
        assert_eq!(u.byte_94(&ctx), facing, "type {kind:#x}");
    }
}

// The states.

#[test]
fn a_walk_ends_in_the_idle_state_facing_the_right_way() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, SOLDIER, 2);
    u.set_turn_delay(&mut ctx, 1);
    u.set_facing(&mut ctx, 4);
    u.set_facing_want(&mut ctx, 5);
    on_the_way(&mut ctx, u, FAR);
    run(&mut ctx);
    assert!(stepped(&ctx, u));
    assert_eq!((u.state(&ctx), u.facing(&ctx)), (2, 4));
    u.set_tile_7e(&mut ctx, HERE);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.facing(&ctx)), (2, 5));
    run(&mut ctx);
    // The standing frame of the type.
    assert_eq!((u.state(&ctx), u.frame(&ctx), SELECTED_UNIT.get(&ctx)), (7, 2, NONE));
}

#[test]
fn a_type_without_a_standing_frame_keeps_animating_after_its_walk() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, 0x1a, 2);
    u.set_frames(&mut ctx, 4);
    u.set_frame(&mut ctx, 2);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.frame(&ctx)), (2, 3));
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.frame(&ctx)), (2, 0));
}

#[test]
fn a_turned_unit_goes_idle_and_drops_the_selection() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, 0x14, 3);
    u.set_turn_delay(&mut ctx, 1);
    u.set_facing(&mut ctx, 4);
    u.set_facing_want(&mut ctx, 5);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.facing(&ctx), SELECTED_UNIT.get(&ctx)), (3, 5, SLOT));
    run(&mut ctx);
    assert_eq!((u.state(&ctx), SELECTED_UNIT.get(&ctx)), (7, NONE));
    // State 6 does so at once.
    let u = unit_in(&mut ctx, 0x14, 6);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), SELECTED_UNIT.get(&ctx)), (7, NONE));
}

#[test]
fn an_idle_unit_turns_once_in_200_draws() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, lucky, facing, after) in
        [(SOLDIER, true, 3, 4), (SOLDIER, true, 16, 1), (0x19, true, 3, 4), (SOLDIER, false, 3, 3), (TRUCK, true, 3, 3)]
    {
        let u = unit_in(&mut ctx, kind, 7);
        u.set_facing(&mut ctx, facing);
        u.set_facing_want(&mut ctx, facing);
        next_random(&mut ctx, |r| r.is_multiple_of(200) == lucky);
        run(&mut ctx);
        assert_eq!((u.facing(&ctx), u.facing_want(&ctx)), (after, after), "type {kind:#x} from {facing}");
    }
}

#[test]
fn an_idle_agent_drifts_its_mood() {
    let mut b = world();
    let mut ctx = b.ctx();
    set_agent_record(&mut ctx, 1, HERE);
    let u = unit_in(&mut ctx, AGENT, 7);
    u.set_byte_ae(&mut ctx, 1);
    u.set_frame(&mut ctx, 4);
    run(&mut ctx);
    assert_eq!((u.frame(&ctx), u.state(&ctx)), (5, 7));
}

/// How many markers of class `class` lie on the map.
fn markers(ctx: &Ctx, want: u8) -> u32 {
    (0..0x1_0000u32).map(|t| class(ctx, t as u16)).filter(|c| c.0 == want).map(|c| c.1 as u32).sum()
}

#[test]
fn a_wrecked_vehicle_leaves_its_scrap_and_its_load() {
    let mut b = world();
    let mut ctx = b.ctx();
    UnitStats::at(TRUCK as u32).set_cost_piece(&mut ctx, 3);
    for (flags, scrap) in [(0, 3), (4, 0)] {
        for t in 0..0x1_0000u32 {
            set_class(&mut ctx, t as u16, 0, 0);
        }
        let u = unit_in(&mut ctx, TRUCK, 4);
        u.set_flags_dc(&mut ctx, flags);
        u.set_word_9a(&mut ctx, 5);
        give(&mut ctx, u, 1, 2);
        run(&mut ctx);
        assert_eq!((markers(&ctx, 0x42), markers(&ctx, 0x43)), (scrap, 2), "flags {flags}");
        assert_eq!((u.state(&ctx), u.on_map(&ctx), u.word_9a(&ctx)), (0, 0, 0));
        assert_eq!(load(&ctx, u), []);
    }
}

#[test]
fn a_dead_walker_plays_its_last_frames_then_leaves_the_map() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, SOLDIER, 4);
    u.set_death_frames(&mut ctx, 3);
    u.set_word_c2(&mut ctx, 0);
    u.set_tile_7c(&mut ctx, HERE + 1);
    for t in [HERE, HERE + 1] {
        crate::units::footprint::occupy(&mut ctx, SLOT as u32, t as u32, 0, 0, 0, 0, 0);
    }
    run(&mut ctx);
    // The first frame frees both its tiles.
    assert_eq!((occupant(&ctx, HERE), occupant(&ctx, HERE + 1)), (None, None));
    assert_eq!((u.frame(&ctx), u.word_c2(&ctx), u.on_map(&ctx)), (1, 1, 1));
    run(&mut ctx);
    run(&mut ctx);
    assert_eq!(occupant(&ctx, HERE), None, "the dead do not mark their tile again");
    assert_eq!((u.frame(&ctx), u.word_c2(&ctx)), (2, 3), "it stays on the last frame");
    u.set_word_c2(&mut ctx, 0x148);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.on_map(&ctx)), (4, 1));
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.on_map(&ctx), u.word_c2(&ctx)), (0, 0, 0x14a));
}

/// The states that work for a building, and the unit type to try each with.
const WORK: [(u8, u8); 3] = [(5, MINER), (0x12, MINER), (0x14, MINER)];

/// A unit off the map that carries for its building [`HOUSE`], under state `state` or, on a walk
/// (state 0x13), under order `state`.
fn inside(ctx: &mut Ctx, state: u8, kind: u8, on_a_walk: bool) -> Unit {
    let u = unit_in(ctx, kind, if on_a_walk { 0x13 } else { state });
    u.set_order(ctx, state as u16);
    u.set_order_tile(ctx, HERE);
    u.set_on_map(ctx, 0);
    u.set_range(ctx, 1);
    u.set_dest_mode(ctx, 2);
    u.set_dest(ctx, HOUSE);
    u.set_order_target(ctx, OTHER_HOUSE);
    u.set_work_tile(ctx, FAR);
    on_the_way(ctx, u, FAR);
    u
}

#[test]
fn a_worker_whose_building_is_lost_comes_out_and_walks_on() {
    let mut b = world();
    let mut ctx = b.ctx();
    Footprint::at(0).set_anchor(&mut ctx, FAR);
    for (state, kind) in WORK {
        for on_a_walk in [false, true] {
            // Taken over by another clan, or in state 3.
            for (owner, building_state) in [(OTHER, 4), (HUMAN, 3)] {
                let what = format!("state {state:#x} walk {on_a_walk} owner {owner}");
                build(&mut ctx, HOUSE, owner, 3, 0x2020).set_state(&mut ctx, building_state);
                build(&mut ctx, OTHER_HOUSE, HUMAN, 3, 0x2828);
                ctx.wr8(TILE_AUX_PTR.get(&ctx) + FAR as u32, 5);
                let before = watchers(&ctx, HUMAN, HERE + 1);
                cover_with_fog(&mut ctx, HUMAN);
                let u = inside(&mut ctx, state, kind, on_a_walk);
                run(&mut ctx);
                assert!(sent_to(&ctx, u, FAR), "{what}");
                assert_eq!((u.on_map(&ctx), u.dest_mode(&ctx), u.dest(&ctx)), (1, 0, NONE), "{what}");
                assert_eq!(occupant(&ctx, HERE), Some(SLOT), "{what}");
                assert_eq!(watchers(&ctx, HUMAN, HERE + 1), before + 1, "{what}");
                // A range of one tile: the fog is gone from 0 to 4.
                assert_eq!(revealed_to(&ctx, HUMAN, HERE), 5, "{what}");
                // A miner (state 5) also gives its place in the mine back.
                assert_eq!(class(&ctx, FAR).1, if state == 5 { 4 } else { 5 }, "{what}");
            }
        }
    }
}

#[test]
fn a_supplier_also_comes_out_when_the_building_it_takes_from_is_lost() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    build(&mut ctx, OTHER_HOUSE, OTHER, 3, 0x2828);
    for on_a_walk in [false, true] {
        let u = inside(&mut ctx, 0x14, MINER, on_a_walk);
        run(&mut ctx);
        assert!(sent_to(&ctx, u, FAR));
        assert_eq!((u.on_map(&ctx), u.dest_mode(&ctx)), (1, 0));
    }
}

#[test]
fn a_worker_already_on_the_map_just_walks_on() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, OTHER, 3, 0x2020);
    let u = inside(&mut ctx, 5, FARMER, false);
    u.set_on_map(&mut ctx, 1);
    run(&mut ctx);
    assert!(sent_to(&ctx, u, FAR));
    assert_eq!((u.dest_mode(&ctx), watchers(&ctx, HUMAN, HERE)), (0, 0));
    // Nobody's units come out without watching the map.
    build(&mut ctx, HOUSE, OTHER, 3, 0x2020);
    let u = inside(&mut ctx, 5, FARMER, false);
    u.set_owner(&mut ctx, NOBODY);
    run(&mut ctx);
    assert_eq!((u.on_map(&ctx), watchers(&ctx, HUMAN, HERE)), (1, 0));
}

#[test]
fn a_worker_with_its_building_carries_on() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    build(&mut ctx, OTHER_HOUSE, HUMAN, 3, 0x2828);
    for (state, kind) in WORK {
        for on_a_walk in [false, true] {
            let u = inside(&mut ctx, state, kind, on_a_walk);
            u.set_on_map(&mut ctx, 1);
            run(&mut ctx);
            assert!(stepped(&ctx, u), "state {state:#x} walk {on_a_walk}");
            assert_eq!((u.dest(&ctx), u.order_target(&ctx)), (HOUSE, OTHER_HOUSE));
        }
    }
}

/// Runs a unit of `kind` in `state` (or on a walk under that order) towards [`FAR`]; whether it goes
/// on (one order step) rather than dropping its target and walking there plainly.
fn goes_on(ctx: &mut Ctx, kind: u8, state: u8, on_a_walk: bool, prepare: impl Fn(&mut Ctx, Unit)) -> bool {
    let u = unit_in(ctx, kind, if on_a_walk { 0x13 } else { state });
    u.set_order(ctx, state as u16);
    on_the_way(ctx, u, FAR);
    prepare(ctx, u);
    run(ctx);
    let on = stepped(ctx, u);
    assert!(on || sent_to(ctx, u, FAR), "type {kind:#x} state {state:#x}: neither");
    on
}

fn for_house(ctx: &mut Ctx, u: Unit) {
    u.set_order_target(ctx, HOUSE);
}

#[test]
fn building_walks_stop_when_the_building_is_in_state_3() {
    let mut b = world();
    let mut ctx = b.ctx();
    let house = build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    for (kind, state) in [(MINER, 0xb), (MINER, 0xf), (SOLDIER, 0xd), (SOLDIER, 0x15)] {
        for on_a_walk in [false, true] {
            // A builder looks at its building only once it works on it (phase 1).
            let phase = |ctx: &mut Ctx, u: Unit| {
                for_house(ctx, u);
                u.set_phase(ctx, (state == 0xb) as u8);
            };
            house.set_state(&mut ctx, 3);
            assert!(!goes_on(&mut ctx, kind, state, on_a_walk, phase), "state {state:#x} walk {on_a_walk}");
            house.set_state(&mut ctx, 4);
            if state != 0xb || on_a_walk {
                assert!(goes_on(&mut ctx, kind, state, on_a_walk, for_house), "state {state:#x} walk {on_a_walk}");
            }
        }
    }
}

#[test]
fn a_builder_walks_to_its_site_before_it_looks_at_the_building() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, 0x2020).set_state(&mut ctx, 3);
    assert!(goes_on(&mut ctx, MINER, 0xb, false, for_house));
}

#[test]
fn entering_a_building_without_one_waits() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, SOLDIER, 0x15);
    on_the_way(&mut ctx, u, FAR);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.tile_7e(&ctx), stepped(&ctx, u)), (0x15, FAR, false));
}

#[test]
fn a_mine_layer_walks_to_its_tile() {
    let mut b = world();
    let mut ctx = b.ctx();
    assert!(goes_on(&mut ctx, 0xe, 0x16, false, |_, _| {}));
}

/// Which buildings a unit may walk to (state 0xd), and that while eating on the way (order 0xd) the
/// original is stricter with type 0xa: it drops every building of its own clan.
#[test]
fn a_unit_walks_only_to_buildings_it_may_use() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, owner, building, enters, still_after_a_meal) in [
        (SOLDIER, HUMAN, 3, true, true),
        (SOLDIER, OTHER, 3, false, false),
        (SOLDIER, NOBODY, 3, false, false),
        (9, NOBODY, 3, true, true),
        (9, OTHER, 3, false, false),
        (0xa, OTHER, 3, true, true),
        (0xa, NOBODY, 3, false, false),
        (0xa, HUMAN, 3, true, false),
        (0xa, HUMAN, 0x10, false, false),
        (0xa, OTHER, 0x10, true, true),
    ] {
        build(&mut ctx, HOUSE, owner, building, 0x2020);
        let what = format!("type {kind:#x}, building {building:#x} of {owner:#x}");
        assert_eq!(goes_on(&mut ctx, kind, 0xd, false, for_house), enters, "{what}");
        assert_eq!(goes_on(&mut ctx, kind, 0xd, true, for_house), still_after_a_meal, "{what}, on a walk");
    }
}

#[test]
fn a_follower_drops_a_leader_that_died_or_changed_sides() {
    let mut b = world();
    let mut ctx = b.ctx();
    let follow = |ctx: &mut Ctx, u: Unit| u.set_target(ctx, MATE);
    for on_a_walk in [false, true] {
        for (owner, state, follows) in [(HUMAN, 7, true), (NOBODY, 7, true), (OTHER, 7, false), (HUMAN, 4, false)] {
            put(&mut ctx, MATE, owner, TRUCK, 0x2020).set_state(&mut ctx, state);
            let on = goes_on(&mut ctx, SOLDIER, 0xd, on_a_walk, follow);
            assert_eq!(on, follows, "leader of {owner:#x} in state {state}, walk {on_a_walk}");
        }
    }
    // Neither a building nor a leader: state 0xd waits, a walk goes on.
    let u = unit_in(&mut ctx, SOLDIER, 0xd);
    on_the_way(&mut ctx, u, FAR);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), stepped(&ctx, u)), (0xd, false));
    assert!(goes_on(&mut ctx, SOLDIER, 0xd, true, |_, _| {}));
}

#[test]
fn a_healer_drops_a_dead_patient() {
    let mut b = world();
    let mut ctx = b.ctx();
    let tend = |ctx: &mut Ctx, u: Unit| u.set_order_target(ctx, MATE);
    for on_a_walk in [false, true] {
        let patient = put(&mut ctx, MATE, HUMAN, TRUCK, FAR);
        assert!(goes_on(&mut ctx, 6, 0xf, on_a_walk, tend));
        patient.set_state(&mut ctx, 0);
        assert!(!goes_on(&mut ctx, 6, 0xf, on_a_walk, tend));
    }
}

#[test]
fn a_marker_is_picked_up_by_the_type_that_gathers_it() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, marker, taken) in [
        (6, 0x42, true),
        (FARMER, 0x43, true),
        (MINER, 0x44, true),
        (MINER, 0x43, false),
        (FARMER, 0x42, false),
        (SOLDIER, 0x42, false),
        (6, 0x36, false),
    ] {
        set_class(&mut ctx, HERE, marker, 3);
        let u = unit_in(&mut ctx, kind, 0x10);
        u.set_work_tile(&mut ctx, HERE);
        run(&mut ctx);
        let what = format!("type {kind} on {marker:#x}");
        if taken {
            // It stays in the state, for the next piece.
            assert_eq!((class(&ctx, HERE), load(&ctx, u)), ((marker, 2), vec![(2, marker as u16 - 0x42)]), "{what}");
            assert_eq!((u.state(&ctx), u.work_tile(&ctx)), (0x10, HERE), "{what}");
        } else {
            assert_eq!((class(&ctx, HERE), load(&ctx, u)), ((marker, 3), vec![]), "{what}");
            assert_eq!((u.state(&ctx), u.work_tile(&ctx)), (7, NONE), "{what}");
        }
    }
}

#[test]
fn picking_up_walks_there_first_and_ends_with_a_full_load() {
    let mut b = world();
    let mut ctx = b.ctx();
    set_class(&mut ctx, HERE, 0x43, 3);
    assert!(goes_on(&mut ctx, FARMER, 0x10, false, |_, _| {}));
    let u = unit_in(&mut ctx, FARMER, 0x10);
    give(&mut ctx, u, 1, 4);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), load(&ctx, u).len(), class(&ctx, HERE)), (7, 4, (0x43, 3)));
}

#[test]
fn a_group_action_drops_the_load_and_ends_the_order() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, FARMER, 0x11);
    give(&mut ctx, u, 1, 2);
    give(&mut ctx, u, 0, 1);
    u.set_dest_mode(&mut ctx, 2);
    u.set_action_arg(&mut ctx, 1);
    u.set_work_tile(&mut ctx, HERE);
    run(&mut ctx);
    assert_eq!((class(&ctx, HERE), load(&ctx, u)), ((0x43, 2), vec![(2, 0)]));
    assert!(sent_to(&ctx, u, HERE));
    assert_eq!((u.dest_mode(&ctx), u.work_tile(&ctx)), (0, NONE));
}

// Attacks. A unit in attack phase 3 ends its attack in one step (state 7, no target).

/// Whether an attack (state or order `state`) with target `mode`, `target` still has its target.
fn keeps_target(ctx: &mut Ctx, state: u8, on_a_walk: bool, mode: u8, target: u16) -> bool {
    let u = unit_in(ctx, SOLDIER, if on_a_walk { 0x13 } else { state });
    u.set_order(ctx, state as u16);
    u.set_attack_phase(ctx, 3);
    u.set_target_mode(ctx, mode);
    u.set_target(ctx, target);
    on_the_way(ctx, u, FAR);
    run(ctx);
    let kept = if on_a_walk { u.target(ctx) == target && stepped(ctx, u) } else { u.state(ctx) == 7 };
    assert!(kept || (u.state(ctx), u.target(ctx), u.tile_7e(ctx)) == (2, NONE, FAR));
    kept
}

#[test]
fn an_attack_on_a_unit_ends_when_the_unit_is_gone() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (state, on_a_walk) in [(1, false), (0x18, false), (1, true), (0x18, true)] {
        let t = put(&mut ctx, MATE, OTHER, SOLDIER, 0x2020);
        assert!(keeps_target(&mut ctx, state, on_a_walk, 1, MATE), "{state:#x} {on_a_walk}");
        t.set_on_map(&mut ctx, 0);
        assert!(!keeps_target(&mut ctx, state, on_a_walk, 1, MATE), "inside something");
        t.set_on_map(&mut ctx, 1);
        t.set_owner(&mut ctx, NOBODY);
        assert!(!keeps_target(&mut ctx, state, on_a_walk, 1, MATE), "abandoned");
        t.set_owner(&mut ctx, OTHER);
        t.set_state(&mut ctx, 4);
        assert!(!keeps_target(&mut ctx, state, on_a_walk, 1, MATE), "dead");
        assert!(!keeps_target(&mut ctx, state, on_a_walk, 1, NONE));
    }
}

#[test]
fn an_attack_on_a_building_ends_when_the_building_is_gone() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (state, on_a_walk) in [(1, false), (1, true)] {
        let house = build(&mut ctx, HOUSE, OTHER, 3, 0x2020);
        assert!(keeps_target(&mut ctx, state, on_a_walk, 3, HOUSE));
        house.set_state(&mut ctx, 3);
        assert!(!keeps_target(&mut ctx, state, on_a_walk, 3, HOUSE));
        house.set_state(&mut ctx, 4);
        house.set_owner(&mut ctx, NOBODY);
        assert!(!keeps_target(&mut ctx, state, on_a_walk, 3, HOUSE));
        assert!(!keeps_target(&mut ctx, state, on_a_walk, 3, NONE));
        // A tile is always there.
        assert!(keeps_target(&mut ctx, state, on_a_walk, 5, 0x2020));
    }
}

#[test]
fn an_ai_unit_that_loses_its_target_tells_its_squad() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, SOLDIER, 1);
    u.set_owner(&mut ctx, AI);
    u.set_target_mode(&mut ctx, 1);
    ai_squad(&mut ctx, u, 0x4a);
    run(&mut ctx);
    // The handler ran (argument 0); the unit itself does not drop the attack.
    assert_eq!((u.tile_7e(&ctx), u.state(&ctx)), (0, 1));
}

// The walk to a meal (state 0x13) and its end.

/// A hungry unit that has arrived at its goal and had been walking to [`FAR`] (state 2).
fn at_the_table(ctx: &mut Ctx, store: u16) -> Unit {
    let u = unit_in(ctx, SOLDIER, 0x13);
    u.set_order(ctx, 2);
    u.set_order_tile(ctx, FAR);
    u.set_rations(ctx, 0);
    u.set_full_rations(ctx, 9);
    // The timer counts one more before the state runs.
    u.set_hunger(ctx, 0);
    u.set_range(ctx, 4);
    u.set_word_c2(ctx, store);
    u
}

#[test]
fn a_meal_from_the_ground_restores_the_unit_and_its_order() {
    let mut b = world();
    let mut ctx = b.ctx();
    set_class(&mut ctx, HERE, 0x43, 2);
    let u = at_the_table(&mut ctx, NONE);
    // Not quite there.
    u.set_offset_x(&mut ctx, 1);
    u.set_byte_88(&mut ctx, 6);
    run(&mut ctx);
    assert_eq!((stepped(&ctx, u), class(&ctx, HERE)), (true, (0x43, 2)));
    let u = at_the_table(&mut ctx, NONE);
    run(&mut ctx);
    assert_eq!((class(&ctx, HERE), u.rations(&ctx), u.hunger(&ctx)), ((0x43, 1), 9, 0));
    assert_eq!((u.state(&ctx), u.tile_7e(&ctx)), (2, FAR));
    assert_eq!(sound_of(&ctx, u), Some((0, LOUDNESS)));
}

#[test]
fn a_meal_at_a_store_costs_the_clan_one_food() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, HERE + 1);
    stock_up(&mut ctx, HUMAN, 5, 6, 7);
    let u = at_the_table(&mut ctx, HOUSE);
    // At a store the unit need not be on its goal tile, only touch the building.
    u.set_tile_7e(&mut ctx, HERE + 1);
    run(&mut ctx);
    assert_eq!((stocks(&ctx, HUMAN), u.rations(&ctx)), ((4, 6, 7), 9));
    assert_eq!((u.state(&ctx), u.tile_7e(&ctx)), (2, FAR));
}

#[test]
fn a_store_that_serves_no_meal_sends_the_unit_to_food_nearby() {
    let mut b = world();
    let mut ctx = b.ctx();
    set_class(&mut ctx, HERE + 0x400, 0x43, 1);
    for (owner, kind, food) in [(OTHER, 3, 5), (HUMAN, 2, 5), (HUMAN, 3, 0)] {
        let what = format!("building {kind} of {owner}, {food} food");
        build(&mut ctx, HOUSE, owner, kind, HERE + 1);
        stock_up(&mut ctx, HUMAN, food, 6, 7);
        let u = at_the_table(&mut ctx, HOUSE);
        run(&mut ctx);
        assert_eq!((u.state(&ctx), u.tile_7e(&ctx), u.rations(&ctx)), (0x13, HERE + 0x400, 0), "{what}");
        assert_eq!((stocks(&ctx, HUMAN).0, sound_of(&ctx, u)), (food, Some((0, LOUDNESS))), "{what}");
    }
}

#[test]
fn a_unit_that_finds_no_food_complains_once_and_goes_on_hungry() {
    let mut b = world();
    let mut ctx = b.ctx();
    // Food out of its sight (four tiles).
    set_class(&mut ctx, HERE + 5, 0x43, 1);
    for (owner, hunger, sound) in [(HUMAN, 0, Some((0xc00, LOUDNESS))), (HUMAN, 1, None), (OTHER, 0, None)] {
        let u = at_the_table(&mut ctx, NONE);
        u.set_owner(&mut ctx, owner);
        u.set_hunger(&mut ctx, hunger);
        run(&mut ctx);
        assert_eq!(sound_of(&ctx, u), sound, "clan {owner}, hungry for {hunger}");
        assert_eq!((u.state(&ctx), u.tile_7e(&ctx), u.rations(&ctx)), (2, FAR, 0));
    }
    // Nor is there a sound where the player does not see.
    hide(&mut ctx, HERE);
    let u = at_the_table(&mut ctx, NONE);
    run(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.state(&ctx)), (None, 2));
}

// The theft (`docs/re/THIEF.md`).

const THIEF: u8 = 0xa;

/// A thief of `clan` beside a building of [`OTHER`] (of [`AI`] when the thief is of [`OTHER`]), about
/// to steal `what`, with a chance of `counter` percent and a draw of 50.
fn thief(ctx: &mut Ctx, clan: u8, what: u8, counter: u8) -> Unit {
    let victim = if clan == HUMAN { OTHER } else { AI };
    build(ctx, HOUSE, victim, 3, HERE + 1);
    build(ctx, OTHER_HOUSE, clan, 3, 0x2828);
    let u = put(ctx, SLOT, clan, THIEF, HERE);
    u.set_state(ctx, 0x17);
    u.set_steal_target(ctx, HOUSE);
    u.set_steal_kind(ctx, what);
    STEAL_COUNTER.set(ctx, clan as u32, counter);
    next_random(ctx, |r| r % 100 == 50);
    SELECTED_UNIT.set(ctx, SLOT);
    u
}

fn vanished(ctx: &Ctx, u: Unit) -> bool {
    (u.state(ctx), u.on_map(ctx), SELECTED_UNIT.get(ctx)) == (0, 0, NONE)
}

#[test]
fn a_thief_drops_a_building_it_cannot_rob() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (owner, state, robs) in [(OTHER, 4, true), (HUMAN, 4, false), (NOBODY, 4, false), (OTHER, 3, false)] {
        build(&mut ctx, HOUSE, owner, 3, 0x2020).set_state(&mut ctx, state);
        for on_a_walk in [false, true] {
            let on = goes_on(&mut ctx, THIEF, 0x17, on_a_walk, for_house);
            assert_eq!(on, robs, "building of {owner:#x} in state {state}, walk {on_a_walk}");
        }
    }
}

#[test]
fn a_thief_that_arrived_elsewhere_heads_for_the_building() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, OTHER, 3, 0x2020);
    let u = unit_in(&mut ctx, THIEF, 0x17);
    u.set_steal_target(&mut ctx, HOUSE);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.tile_7e(&ctx)), (0x17, 0x2020));
    assert_eq!(u.tile_7c(&ctx), HERE + 0x101, "and takes the first step");
}

#[test]
fn a_caught_thief_is_lost_and_lowers_the_next_chance() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (counter, after) in [(49, 44), (3, 0)] {
        stock_up(&mut ctx, OTHER, 100, 100, 100);
        let u = thief(&mut ctx, HUMAN, 1, counter);
        run(&mut ctx);
        assert!(vanished(&ctx, u));
        assert_eq!((STEAL_COUNTER.get(&ctx, 0), stocks(&ctx, OTHER)), (after, (100, 100, 100)));
    }
    assert_eq!(messages(&ctx), [(0xa, 0x1f6), (0xa, 0x1f6)]);
    // Another clan's thief: the player hears nothing.
    let u = thief(&mut ctx, OTHER, 1, 10);
    run(&mut ctx);
    assert!(vanished(&ctx, u));
    assert_eq!((STEAL_COUNTER.get(&ctx, OTHER as u32), messages(&ctx).len()), (5, 2));
}

#[test]
fn a_thief_takes_half_of_what_lies_above_the_theft_floor() {
    let mut b = world();
    let mut ctx = b.ctx();
    GrudgeEvent::at(3).set_delta(&mut ctx, -5);
    // What is stolen (modulo 3): metal scraps, food, stone.
    for (what, left, got) in [
        (0, (100, 60, 21), (1, 2, 23)),
        (1, (60, 60, 41), (41, 2, 3)),
        (2, (100, 30, 41), (1, 32, 3)),
        (4, (60, 60, 41), (41, 2, 3)),
    ] {
        stock_up(&mut ctx, OTHER, 100, 60, 41);
        stock(OTHER as u32, FOOD).set_theft_floor(&mut ctx, 20);
        stock_up(&mut ctx, HUMAN, 1, 2, 3);
        player(&ctx, OTHER as u32).set_attitude(&mut ctx, HUMAN as u32, 0);
        // A draw equal to the counter succeeds.
        let u = thief(&mut ctx, HUMAN, what, 50);
        run(&mut ctx);
        assert_eq!((stocks(&ctx, OTHER), stocks(&ctx, HUMAN)), (left, got), "stealing {what}");
        assert!(vanished(&ctx, u));
        assert_eq!(STEAL_COUNTER.get(&ctx, 0), 25);
        assert_eq!(player(&ctx, OTHER as u32).attitude(&ctx, HUMAN as u32), -5);
        assert_eq!(messages(&ctx).last(), Some(&(0xa, 0x1f5)));
    }
}

#[test]
fn a_thief_brings_a_technology_only_from_a_clan_that_is_ahead() {
    let mut b = world();
    let mut ctx = b.ctx();
    GrudgeEvent::at(4).set_delta(&mut ctx, -7);
    let level = |ctx: &Ctx, clan: u8| ResearchState::at(clan as u32).level(ctx, MILITARY);
    for (mine, theirs, after, counter, message) in [
        (2, 4, 3, 40, 0x1f5),
        // F06: nothing to steal, and the player is told.
        (4, 4, 4, 80, 0x1f7),
        (5, 4, 5, 80, 0x1f7),
    ] {
        for clan in [HUMAN, OTHER] {
            let victim = if clan == HUMAN { OTHER } else { AI };
            for (c, v) in [(clan, mine), (victim, theirs)] {
                ResearchState::at(c as u32).set_level(&mut ctx, MILITARY, v);
                ResearchState::at(c as u32).set_area(&mut ctx, MILITARY as u8);
            }
            player(&ctx, victim as u32).set_attitude(&mut ctx, clan as u32, 0);
            let told = messages(&ctx).len();
            let u = thief(&mut ctx, clan, 3, 80);
            run(&mut ctx);
            assert!(vanished(&ctx, u));
            assert_eq!((level(&ctx, clan), level(&ctx, victim)), (after, theirs), "{mine} against {theirs}");
            assert_eq!(STEAL_COUNTER.get(&ctx, clan as u32), counter);
            assert_eq!(player(&ctx, victim as u32).attitude(&ctx, clan as u32), -7);
            let news = messages(&ctx)[told..].to_vec();
            assert_eq!(news, if clan == HUMAN { vec![(0xa, message)] } else { vec![] });
        }
    }
}
