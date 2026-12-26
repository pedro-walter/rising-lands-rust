//! Tests of the smaller unit functions: orders ([`super::orders`]), the small operations
//! ([`super::ops`]), group commands ([`super::gather`]), rectangle selection
//! ([`super::select`]), occupants ([`super::occupants`]) and the clan agent
//! ([`super::clan_agent`]).

use super::{clan_agent, gather, occupants, ops, orders, select};
use crate::buildings::test_world::*;
use crate::groups::List;
use crate::layout::ranking::CLAN_RECORDS;
use crate::layout::sections::IniSection;
use crate::layout::sound::BANK_C;
use crate::layout::units::{SELECTED_UNIT, Unit, UnitList, unit};
use crate::port::{Ctx, Mem};
use crate::rules::Fix;

const HERE: u16 = 0x2020;
const FAR: u16 = 0x3838;
const U: u16 = 1;
const V: u16 = 2;
const B: u16 = 3;

fn at(dx: i32, dy: i32) -> u16 {
    (HERE as i32 + dy * 0x100 + dx) as u16
}

fn idle(ctx: &mut Ctx, kind: u8) -> Unit {
    let u = put(ctx, U, HUMAN, kind, HERE);
    u.set_order_state(ctx, 3);
    u
}

#[test]
fn state_f_towards_a_unit_aims_at_its_tile() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 1);
    put(&mut ctx, V, OTHER, 1, FAR);
    SELECTED_UNIT.set(&mut ctx, U);
    orders::start_state_f_unit(&mut ctx, U, V);
    assert_eq!((u.state(&ctx), u.goal(&ctx), u.work_tile(&ctx), u.order_target(&ctx)), (0xf, FAR, FAR, V));
    assert_eq!((u.order_state(&ctx), SELECTED_UNIT.get(&ctx)), (0, NONE));
}

#[test]
fn a_new_patrol_resets_the_queue() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 1);
    u.set_waypoint_count(&mut ctx, 5);
    orders::start_state_16(&mut ctx, U, FAR);
    assert_eq!((u.state(&ctx), u.goal(&ctx), u.work_tile(&ctx), u.waypoint_count(&ctx)), (0x16, FAR, FAR, 0));
}

#[test]
fn a_wall_builder_queues_further_tiles() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 7);
    orders::start_build(&mut ctx, U, 9, FAR as u32);
    assert_eq!((u.state(&ctx), u.site_kind(&ctx), u.goal(&ctx), u.waypoint_count(&ctx)), (0xb, 9, FAR, 0));
    orders::start_build(&mut ctx, U, 2, at(1, 0) as u32);
    assert_eq!((u.site_kind(&ctx), u.waypoint_count(&ctx), u.waypoints(&ctx, 0)), (9, 1, at(1, 0)));
}

#[test]
fn a_type_six_sent_to_grain_harvests_it() {
    for (kind, class, state) in [(6u8, 0x42u8, 5u8), (6, 0x36, 5), (6, 0x43, 2), (1, 0x42, 2)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = idle(&mut ctx, kind);
        set_class(&mut ctx, FAR, class, 1);
        orders::send_to(&mut ctx, U, FAR);
        assert_eq!((u.state(&ctx), u.goal(&ctx)), (state, FAR), "type {kind} class {class:#x}");
        if state == 5 {
            assert_eq!((u.phase(&ctx), u.work_tile(&ctx)), (1, FAR));
        }
    }
}

#[test]
fn only_type_four_casts() {
    for (kind, mode, target, state) in
        [(4u8, 5u8, FAR, 0x18u8), (4, 1, V, 0x18), (4, 1, U, 2), (4, 3, B, 2), (1, 5, FAR, 2)]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = idle(&mut ctx, kind);
        u.set_attack_phase(&mut ctx, 9);
        orders::start_state_18(&mut ctx, U, 6, mode, target);
        assert_eq!(u.state(&ctx), state, "type {kind} mode {mode}");
        assert_eq!(u.spell(&ctx), if kind == 4 { 6 } else { 0 });
        if state == 0x18 {
            assert_eq!((u.attack_phase(&ctx), u.target_mode(&ctx), u.target(&ctx)), (0, mode, target));
        }
    }
}

#[test]
fn attacking_the_same_thing_again_changes_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 1);
    orders::start_attack(&mut ctx, U, 3, B);
    assert_eq!(u.state(&ctx), 1);
    u.set_order_state(&mut ctx, 3);
    u.set_attack_phase(&mut ctx, 4);
    orders::start_attack(&mut ctx, U, 3, B);
    assert_eq!((u.order_state(&ctx), u.attack_phase(&ctx)), (3, 4));
}

/// Whether the unit reaches its target of `mode`.
fn reaches(ctx: &mut Ctx, mode: u8, target: u16) -> bool {
    orders::in_reach_reg(ctx, U, mode, target) & 0xff != 0
}

#[test]
fn a_caster_reaches_by_its_spells_range_and_never_by_touch() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 4);
    u.set_state(&mut ctx, 0x18);
    u.set_spell(&mut ctx, 2);
    IniSection::at(2).set_range_sq(&mut ctx, 9);
    u.set_target(&mut ctx, at(3, 0));
    assert!(reaches(&mut ctx, 5, 0));
    u.set_target(&mut ctx, at(4, 0));
    assert!(!reaches(&mut ctx, 5, 0));
    put(&mut ctx, V, OTHER, 1, at(1, 1));
    IniSection::at(2).set_range_sq(&mut ctx, 0);
    assert!(!reaches(&mut ctx, 1, V), "next to it is not enough");
}

#[test]
fn touch_reaches_units_buildings_and_tiles() {
    let mut b = town();
    let mut ctx = b.ctx();
    idle(&mut ctx, 1);
    put(&mut ctx, V, OTHER, 1, at(1, 1));
    house(&mut ctx, B, OTHER, 2, at(1, -1));
    assert!(reaches(&mut ctx, 1, V));
    assert!(reaches(&mut ctx, 3, B));
    // A tile: touched by the target given, measured to the one in the record.
    let u = unit(&ctx, U as u32);
    u.set_target(&mut ctx, at(-1, 1));
    assert!(reaches(&mut ctx, 5, at(-1, 1)));
    u.set_target(&mut ctx, at(2, 0));
    assert!(!reaches(&mut ctx, 5, at(2, 0)));
}

#[test]
fn types_above_the_known_ones_reach_by_the_frame_words_size() {
    let mut b = town();
    let mut ctx = b.ctx();
    idle(&mut ctx, 0x1a);
    put(&mut ctx, V, OTHER, 1, at(1, 1));
    // The size is read from two stale words below the stack pointer.
    let sp = ctx.sp();
    ctx.wr16(sp - 0x28, 1);
    ctx.wr16(sp - 0x28 + 0xc, 1);
    assert_eq!(ops::touches_footprint_reg(&mut ctx, U, V) & 0xff, 1);
    ctx.wr32(sp - 0x20, 1);
    ctx.wr32(sp - 0x24, 1);
    assert_eq!(ops::footprint_contains(&mut ctx, U, at(1, 1)) & 0xff, 1);
    assert_eq!(ops::footprint_contains(&mut ctx, U, at(2, 1)) & 0xff, 0);
}

#[test]
fn the_grown_footprint_is_two_by_two_for_wide_types() {
    for (kind, inside, outside) in
        [(1u8, [at(-1, -1), at(1, 1)], [at(-2, 0), at(0, 2)]), (3, [at(-2, -2), at(1, 1)], [at(-3, 0), at(2, 0)])]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        idle(&mut ctx, kind);
        let v = put(&mut ctx, V, OTHER, 1, HERE);
        for (tiles, want) in [(inside, 1), (outside, 0)] {
            for t in tiles {
                v.set_tile(&mut ctx, t);
                v.set_next_tile(&mut ctx, t);
                assert_eq!(ops::touches_footprint_reg(&mut ctx, U, V) & 0xff, want, "type {kind} tile {t:#x}");
                assert_eq!(ops::footprint_contains(&mut ctx, U, t) & 0xff, want, "type {kind} tile {t:#x}");
            }
        }
    }
}

#[test]
fn a_unit_between_tiles_touches_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 1);
    put(&mut ctx, V, OTHER, 1, at(1, 0));
    for (x, y) in [(1, 0), (0, 0xff)] {
        u.set_offset_x(&mut ctx, x);
        u.set_offset_y(&mut ctx, y);
        assert_eq!(ops::touches_footprint_reg(&mut ctx, U, V) & 0xff, 0);
        assert_eq!(ops::footprint_contains(&mut ctx, U, at(1, 0)) & 0xff, 0);
    }
}

#[test]
fn the_footprint_at_the_maps_edge_is_cut() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 1);
    u.set_tile(&mut ctx, 0);
    assert_eq!(ops::footprint_contains(&mut ctx, U, 0x0101) & 0xff, 1);
    assert_eq!(ops::footprint_contains(&mut ctx, U, 0x0102) & 0xff, 0);
    assert_eq!(ops::footprint_contains(&mut ctx, U, 0x0201) & 0xff, 0);
    u.set_tile(&mut ctx, 0xffff);
    assert_eq!(ops::footprint_contains(&mut ctx, U, 0xfefe) & 0xff, 1);
    assert_eq!(ops::footprint_contains(&mut ctx, U, 0xfffd) & 0xff, 0);
}

#[test]
fn resetting_a_trainer_stops_its_building() {
    for (level, rising) in [(0xf, 0), (3, 1)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = idle(&mut ctx, 0xd);
        let h = house(&mut ctx, B, HUMAN, 2, FAR);
        h.set_training_active(&mut ctx, 1);
        h.set_level(&mut ctx, level);
        h.set_level_rising(&mut ctx, 1);
        u.set_order_target(&mut ctx, B);
        ops::reset_to_state_2(&mut ctx, U);
        assert_eq!((h.training_active(&ctx), h.level_rising(&ctx), u.state(&ctx)), (0, rising, 2));
    }
}

/// The unit is sent into a building of `building` in `state`: its next state and where it walks.
fn enter(kind: u8, building: u8, state: u8) -> (u8, u16, u16) {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, kind);
    let h = house(&mut ctx, B, HUMAN, building, FAR);
    h.set_state(&mut ctx, state);
    u.set_work_tile(&mut ctx, NONE);
    ops::enter_building(&mut ctx, U, B);
    assert_eq!((u.order_target(&ctx), u.order_state(&ctx)), (B, 0));
    (u.state(&ctx), u.goal(&ctx), u.work_tile(&ctx))
}

#[test]
fn entering_aims_by_building_and_unit_type() {
    // The building's tile for the unit: see `buildings::area::tile_sprite`.
    assert_eq!(enter(1, 8, 4), (0x15, FAR + 0x303, FAR + 0x303));
    assert_eq!(enter(3, 8, 4), (0x15, FAR + 0x403, FAR + 0x403));
    assert_eq!(enter(0xb, 8, 4), (0x15, FAR + 0x403, FAR + 0x403));
    assert_eq!(enter(9, 8, 4), (0xd, FAR, NONE));
    assert_eq!(enter(0xb, 0xe, 2), (0xd, FAR + 0x402, FAR + 0x402));
    assert_eq!(enter(0xb, 0xe, 4), (0xd, FAR, NONE));
    assert_eq!(enter(1, 0xe, 2), (0xd, FAR, NONE));
    assert_eq!(enter(0x10, 0x12, 4), (0xd, FAR + 1, FAR + 1));
    assert_eq!(enter(1, 0x12, 4), (0xd, FAR, NONE));
}

#[test]
fn kind_codes() {
    let mut b = town();
    let mut ctx = b.ctx();
    let codes: Vec<u32> = (0..0x13).map(|k| ops::kind_code(&mut ctx, k)).collect();
    assert_eq!(codes, [0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 1, 2, 5, 1, 3, 1, 6, 0]);
}

#[test]
fn other_frame_animations_leave_other_types_and_phases_alone() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 1);
    u.set_frame_ticks(&mut ctx, 0);
    u.set_frame_delay(&mut ctx, 9);
    u.set_phase(&mut ctx, 1);
    ops::advance_frame_b(&mut ctx, U);
    ops::advance_frame_c(&mut ctx, U);
    assert_eq!(u.frame_ticks(&ctx), 0);
    u.set_kind(&mut ctx, 0x1a);
    ops::advance_frame(&mut ctx, U);
    assert_eq!(u.frame_ticks(&ctx), 0);
    u.set_kind(&mut ctx, 1);
    u.set_attack_phase(&mut ctx, 2);
    ops::advance_frame(&mut ctx, U);
    assert_eq!(u.frame_ticks(&ctx), 0);
}

/// A carrier of `kind` with the members listed.
fn group(ctx: &mut Ctx, kind: u8, members: &[(u16, u8)]) -> Unit {
    let h = put(ctx, U, HUMAN, kind, HERE);
    h.set_state(ctx, 0x11);
    for &(slot, k) in members {
        let m = put(ctx, slot, HUMAN, k, HERE);
        m.set_state(ctx, 0xe);
        crate::groups::add(ctx, List::from_address(h.load_len_addr()), 1, slot);
    }
    h
}

#[test]
fn command_one_brings_out_every_follower() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = group(&mut ctx, 0x12, &[(5, 1), (6, 2), (7, 3)]);
    gather::group_command(&mut ctx, U, 1, 0);
    assert_eq!(load(&ctx, h), [(1, 7)], "the type 3 is no follower");
    assert_eq!([5, 6].map(|s| unit(&ctx, s).state(&ctx)), [7, 7]);
    gather::group_command(&mut ctx, U, 3, 0);
    assert_eq!((h.state(&ctx), load(&ctx, h).len()), (0x11, 1), "no such mode");
}

#[test]
fn command_two_sends_to_a_tile_of_the_class() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 1);
    set_class(&mut ctx, at(3, 0), 0x44, 1);
    SELECTED_UNIT.set(&mut ctx, U);
    gather::group_command(&mut ctx, U, 2, 2);
    assert_eq!((u.state(&ctx), u.goal(&ctx), u.dest_mode(&ctx), u.action_arg(&ctx)), (0x11, at(3, 0), 2, 2));
    assert_eq!((SELECTED_UNIT.get(&ctx), u.order_state(&ctx)), (NONE, 0));

    // Target 0: any tile of class 0, here the unit's own.
    gather::group_command(&mut ctx, U, 2, 0);
    assert_eq!((u.state(&ctx), u.goal(&ctx), u.action_arg(&ctx)), (0x11, HERE, 0));
}

#[test]
fn command_two_without_the_class_nearby() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = idle(&mut ctx, 1);
    // Nothing of class 0 within ten tiles.
    fill_class(&mut ctx, 0x1c);
    gather::group_command(&mut ctx, U, 2, 0);
    assert_eq!(u.state(&ctx), 2);
    // The class is nowhere and the tile takes nothing: sent to its own tile.
    u.set_next_tile(&mut ctx, FAR);
    gather::group_command(&mut ctx, U, 2, 2);
    assert_eq!((u.state(&ctx), u.goal(&ctx)), (2, FAR));
    // Not nearby, but the unit's own tile takes it.
    set_class(&mut ctx, HERE, 0, 0);
    gather::group_command(&mut ctx, U, 2, 2);
    assert_eq!((u.state(&ctx), u.goal(&ctx)), (0x11, HERE));
}

fn add_sounds(ctx: &mut Ctx, kinds: &[u8], codes: &[u32]) {
    let mut n = ctx.rd16(BANK_C + 4) as u32;
    let table = ctx.rd32(BANK_C + 0xc);
    for &k in kinds {
        for &c in codes {
            ctx.wr32(table + n * 12, (k as u32) << 16 | c << 8);
            n += 1;
        }
    }
    ctx.wr16(BANK_C + 4, n as u16);
}

/// Selects the rectangle for the human clan and returns its list.
fn selected(ctx: &mut Ctx, a: u16, b: u16) -> Vec<u16> {
    let l = UnitList::at(HUMAN as u32);
    select::select_in_rect(ctx, HUMAN, a, b);
    (0..l.len(ctx) as u32).map(|i| ctx.rd16(l.addr + 2 + i * 2)).collect()
}

#[test]
fn a_rectangle_selects_the_selectable_units_of_the_clan_in_it() {
    let mut b = town();
    let mut ctx = b.ctx();
    add_sounds(&mut ctx, &[1], &[8]);
    let inside = put(&mut ctx, 1, HUMAN, 1, at(1, 1));
    let outside = put(&mut ctx, 2, HUMAN, 1, FAR);
    let theirs = put(&mut ctx, 3, OTHER, 1, at(1, 0));
    let joined = put(&mut ctx, 4, HUMAN, 1, at(0, 1));
    joined.set_state(&mut ctx, 0xe);
    let dead = put(&mut ctx, 5, HUMAN, 1, at(2, 1));
    dead.set_state(&mut ctx, 0);
    let off = put(&mut ctx, 6, HUMAN, 1, at(2, 2));
    off.set_on_map(&mut ctx, 0);
    let ghost = put(&mut ctx, 7, HUMAN, 0x10, at(3, 2));
    ghost.set_state(&mut ctx, 0xd);
    let second = put(&mut ctx, 8, HUMAN, 1, at(3, 3));
    outside.set_list_flag(&mut ctx, 1);
    // The corners in the wrong order in both directions.
    assert_eq!(selected(&mut ctx, at(4, 0), at(0, 4)), [1, 8]);
    assert_eq!([inside, second].map(|u| u.list_flag(&ctx)), [1, 1]);
    assert_eq!([outside, theirs, joined, dead, off, ghost].map(|u| u.list_flag(&ctx)), [0; 6]);
    assert_eq!(sound_of(&ctx, inside).map(|s| s.0), Some(0x800));
    assert_eq!(sound_of(&ctx, second), None);
    // A new rectangle replaces the old list.
    assert_eq!(selected(&mut ctx, FAR, FAR), [2]);
    assert_eq!([inside, second, outside].map(|u| u.list_flag(&ctx)), [0, 0, 1]);
}

#[test]
fn the_first_speaker_of_a_selection() {
    for (kind, state, voice) in [(7u8, 7u8, 8u32), (7, 0xb, 0x16), (7, 0xf, 0x16), (1, 0xb, 1)] {
        let mut b = town();
        let mut ctx = b.ctx();
        add_sounds(&mut ctx, &[0xa, 0xb, 0x10, kind], &[8, 0x16]);
        // Types 0xa and 0xb-0x10 are silent. A busy channel is released only for a type 7 (else the
        // sound 1 played before goes on).
        for (slot, k) in [(1, 0xa), (2, 0xb), (3, 0x10)] {
            put(&mut ctx, slot, HUMAN, k, at(slot as i32, 0));
        }
        let u = put(&mut ctx, 4, HUMAN, kind, at(4, 0));
        u.set_state(&mut ctx, state);
        if state != 7 {
            play(&mut ctx, u, 0x100);
        }
        assert_eq!(selected(&mut ctx, HERE, at(5, 0)), [1, 2, 3, 4]);
        assert_eq!(sound_of(&ctx, u).map(|s| s.0 >> 8), Some(voice), "type {kind} state {state:#x}");
        assert_eq!([1, 2, 3].map(|s| sound_of(&ctx, unit(&ctx, s))), [None; 3]);
    }
}

#[test]
fn another_clans_selection_is_silent_and_capped() {
    let mut b = town();
    let mut ctx = b.ctx();
    add_sounds(&mut ctx, &[1], &[8]);
    for slot in 0..260 {
        put(&mut ctx, slot, OTHER, 1, HERE);
    }
    select::select_in_rect(&mut ctx, OTHER, HERE, HERE);
    assert_eq!(UnitList::at(OTHER as u32).len(&ctx), 255);
    assert_eq!(sound_of(&ctx, unit(&ctx, 0)), None);
}

#[test]
fn taking_out_an_empty_entry_or_an_unknown_kind_does_nothing() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = group(&mut ctx, 0xb, &[]);
    crate::groups::add(&mut ctx, List::from_address(h.load_len_addr()), 3, 9);
    occupants::take_out(&mut ctx, U, 0);
    occupants::take_out(&mut ctx, U, 1);
    assert_eq!((load(&ctx, h), h.owner(&ctx)), (vec![(3, 9)], HUMAN));
}

#[test]
fn a_marker_with_no_room_stays_in() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = group(&mut ctx, 2, &[]);
    give(&mut ctx, h, 1, 1);
    fill_class(&mut ctx, 0x1c);
    occupants::take_out(&mut ctx, U, 0);
    assert_eq!(load(&ctx, h), [(2, 1)]);
}

#[test]
fn an_occupant_of_a_dead_holder_is_hurt_or_dies() {
    for (flags, state, want_state, want_hp) in [(0u8, 0xeu8, 7u8, 50u16), (4, 0xe, 0, 99), (4, 0, 0, 99), (4, 4, 4, 99)]
    {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = group(&mut ctx, 2, &[(5, 1)]);
        h.set_state(&mut ctx, 4);
        let m = unit(&ctx, 5);
        m.set_state(&mut ctx, state);
        m.set_health(&mut ctx, 99);
        m.set_flags_dc(&mut ctx, flags);
        SELECTED_UNIT.set(&mut ctx, 5);
        occupants::take_out(&mut ctx, U, 0);
        assert_eq!((m.state(&ctx), m.health(&ctx)), (want_state, want_hp), "flags {flags} state {state}");
        if flags == 4 {
            assert_eq!(m.tile(&ctx), HERE);
            assert_eq!(SELECTED_UNIT.get(&ctx), if state == 0xe { NONE } else { 5 });
        } else {
            assert_ne!(m.tile(&ctx), HERE);
        }
    }
}

#[test]
fn a_worker_of_type_nine_is_reported_to_the_ai() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = put(&mut ctx, U, AI, 2, HERE);
    let m = put(&mut ctx, 5, AI, 9, HERE);
    m.set_state(&mut ctx, 0xe);
    let s = squad(&mut ctx, 10, &[5]);
    crate::groups::add(&mut ctx, List::from_address(h.load_len_addr()), 1, 5);
    occupants::take_out(&mut ctx, U, 0);
    assert_eq!(load(&ctx, h), []);
    assert_eq!(members(&ctx, s), [], "event 0x42 takes it out of the squad of those inside");
}

#[test]
fn with_fix_c39_a_full_surrounding_sends_goods_far() {
    let mut b = fixed(town());
    let mut ctx = b.ctx();
    assert!(ctx.rules().has(Fix::C39));
    let h = group(&mut ctx, 2, &[]);
    give(&mut ctx, h, 1, 1);
    fill_class(&mut ctx, 0x1c);
    set_class(&mut ctx, at(0x10, 0x10), 0, 0);
    occupants::take_out_all(&mut ctx, U);
    assert_eq!(load(&ctx, h), []);
    assert_eq!(class(&ctx, at(0x10, 0x10)), (0x43, 1));
    // Nowhere at all: the goods are lost.
    give(&mut ctx, h, 1, 1);
    fill_class(&mut ctx, 0x1c);
    occupants::take_out_all(&mut ctx, U);
    assert_eq!(load(&ctx, h), []);
}

#[test]
fn the_first_hold_spawns_the_agent_and_sends_it_to_the_clans_building() {
    for (building, extra) in [(2u8, 0u16), (0x12, 0x200)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let rec = CLAN_RECORDS + HUMAN as u32 * 8;
        ctx.wr16(rec + 4, NONE);
        house(&mut ctx, B, HUMAN, building, FAR);
        clan_agent::acquire(&mut ctx, HUMAN);
        let slot = ctx.rd16(rec + 4);
        let u = unit(&ctx, slot as u32);
        assert_eq!((u.kind(&ctx), u.owner(&ctx), u.on_map(&ctx)), (0x11, HUMAN, 1), "building {building:#x}");
        assert_eq!((u.goal(&ctx), u.state(&ctx)), (FAR + extra, 2));
        assert!(ctx.rd16(rec + 6) < 64, "a map column");
        assert_eq!(ctx.rd16(rec), 1);
        // A second hold only counts.
        u.set_goal(&mut ctx, HERE);
        clan_agent::acquire(&mut ctx, HUMAN);
        assert_eq!((ctx.rd16(rec), u.goal(&ctx)), (2, HERE));
    }
}

#[test]
fn a_kept_agent_is_used_again_and_the_last_release_sends_it_off() {
    let mut b = town();
    let mut ctx = b.ctx();
    let rec = CLAN_RECORDS + HUMAN as u32 * 8;
    let u = put(&mut ctx, U, HUMAN, 0x11, HERE);
    ctx.wr16(rec + 4, U);
    ctx.wr16(rec + 6, at(0, 5));
    house(&mut ctx, B, HUMAN, 2, FAR);
    clan_agent::release(&mut ctx, HUMAN);
    assert_eq!(ctx.rd16(rec), 0, "nothing to release");
    clan_agent::acquire(&mut ctx, HUMAN);
    assert_eq!((u.goal(&ctx), ctx.rd16(rec)), (FAR, 1));
    clan_agent::acquire(&mut ctx, HUMAN);
    u.set_goal(&mut ctx, HERE);
    clan_agent::release(&mut ctx, HUMAN);
    assert_eq!((ctx.rd16(rec), u.goal(&ctx)), (1, HERE));
    SELECTED_UNIT.set(&mut ctx, U);
    u.set_state(&mut ctx, 7);
    clan_agent::release(&mut ctx, HUMAN);
    assert_eq!((ctx.rd16(rec), u.goal(&ctx), SELECTED_UNIT.get(&ctx)), (0, at(0, 5), NONE));
}

#[test]
fn releasing_a_dead_agent_only_sends_the_order() {
    let mut b = town();
    let mut ctx = b.ctx();
    let rec = CLAN_RECORDS + HUMAN as u32 * 8;
    let u = put(&mut ctx, U, HUMAN, 0x11, HERE);
    u.set_state(&mut ctx, 4);
    ctx.wr16(rec, 1);
    ctx.wr16(rec + 4, U);
    ctx.wr16(rec + 6, FAR);
    clan_agent::release(&mut ctx, HUMAN);
    assert_eq!(u.goal(&ctx), FAR);
}
