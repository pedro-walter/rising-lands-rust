use super::test_world::*;
use super::work::step;
use crate::buildings::set_flag_75;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::Building;
use crate::layout::map::{Footprint, TILE_IMAGES_PTR};
use crate::layout::players::clan_entry;
use crate::layout::sprites::TINT_COLOURS;
use crate::layout::units::{SELECTED_UNIT, Unit};
use crate::minimap::BUF_LAYER_B;
use crate::port::{Ctx, Mem};

/// The three gathering types with a machine of their own, and the picker.
const FARMER: u8 = 5;
const PICKER: u8 = 6;
const MINER: u8 = 7;
const HARVESTER: u8 = 0xd;

const SLOT: u16 = 1;
const HERE: u16 = 0x1010;
/// Out of reach of every "near" search from [`HERE`].
const FAR: u16 = 0x3030;
/// A building in the tests that need one.
const HOUSE: u16 = 3;

/// What +0x82 says about +0x80.
const NOWHERE: u8 = 0;
const TO_TILE: u8 = 1;
const TO_BUILDING: u8 = 2;

/// A selected worker at [`HERE`] in state 5 (working) and the given phase.
fn worker(ctx: &mut Ctx, kind: u8, phase: u8) -> Unit {
    let u = put(ctx, SLOT, HUMAN, kind, HERE);
    u.set_state(ctx, 5);
    u.set_phase(ctx, phase);
    SELECTED_UNIT.set(ctx, SLOT);
    u
}

fn send(ctx: &mut Ctx, u: Unit, mode: u8, dest: u16) {
    u.set_dest_mode(ctx, mode);
    u.set_dest(ctx, dest);
}

fn run(ctx: &mut Ctx) {
    step(ctx, SLOT as u32);
}

/// The unit was put in state 7, which also drops the selection.
fn stopped(ctx: &Ctx, u: Unit) -> bool {
    u.state(ctx) == 7 && SELECTED_UNIT.get(ctx) == NONE
}

fn set_image(ctx: &mut Ctx, tile: u16, image: u16) {
    crate::map::tiles::tile_set_image(ctx, tile as u32, image);
}

fn image(ctx: &Ctx, tile: u16) -> u16 {
    ctx.rd16(TILE_IMAGES_PTR.get(ctx) + tile as u32 * 2)
}

/// The clan's bonus (table field 3) on the reload time of `kind`.
fn set_speed_bonus(ctx: &mut Ctx, kind: u8, v: u16) {
    clan_entry(HUMAN as u32, kind as u32).set_w4(ctx, v);
}

/// Makes the tile the unit stands on count as taken for itself: a unit whose byte +0xab is set
/// does not cover its tile for the ground test (mode 1).
fn trap(ctx: &mut Ctx, u: Unit) {
    u.set_mode(ctx, 1);
    block(ctx, HERE);
}

fn free(ctx: &mut Ctx) {
    crate::map::tiles::tile_flags_clear(ctx, HERE as u32, 1);
}

#[test]
fn other_types_are_left_alone() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = put(&mut ctx, 2, HUMAN, 8, HERE);
    u.set_phase(&mut ctx, 1);
    u.set_byte_8b(&mut ctx, 3);
    step(&mut ctx, 0xabcd_0002);
    assert_eq!((u.phase(&ctx), u.byte_8b(&ctx)), (1, 3));
}

#[test]
fn unknown_phases_do_nothing() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, phase) in [(FARMER, 4), (PICKER, 0), (MINER, 6), (HARVESTER, 5)] {
        let u = worker(&mut ctx, kind, phase);
        on_the_way(&mut ctx, u, FAR);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.state(&ctx), u.byte_8b(&ctx)), (phase, 5, 0), "type {kind:#x}");
    }
}

/// Type and phase of every walk that ends at +0x7e: until then each step is one order step.
#[test]
fn walking_phases_take_an_order_step_until_the_target() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, FAR);
    for (kind, phase, mode) in [
        (FARMER, 0, NOWHERE),
        (FARMER, 2, TO_TILE),
        (FARMER, 2, TO_BUILDING),
        (PICKER, 1, NOWHERE),
        (PICKER, 2, NOWHERE),
        (MINER, 0, NOWHERE),
        (MINER, 3, TO_TILE),
        (MINER, 3, TO_BUILDING),
        (HARVESTER, 0, NOWHERE),
        (HARVESTER, 2, TO_TILE),
        (HARVESTER, 2, TO_BUILDING),
    ] {
        let u = worker(&mut ctx, kind, phase);
        send(&mut ctx, u, mode, HOUSE);
        u.set_order_target(&mut ctx, HOUSE);
        on_the_way(&mut ctx, u, 0x1015);
        run(&mut ctx);
        assert!(stepped(&ctx, u), "type {kind:#x} phase {phase} mode {mode}");
        assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.state(&ctx)), (phase, 0x1015, 5));
    }
}

// Type 7, the miner.

#[test]
fn a_full_miner_heads_for_its_unloading_tile() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, MINER, 0);
    give(&mut ctx, u, 2, 4);
    // The tile takes the load (class 0).
    send(&mut ctx, u, TO_TILE, FAR);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.dest(&ctx)), (3, FAR, FAR));
    // It does not: the nearest tile of class 0x44 within 10 instead.
    u.set_phase(&mut ctx, 0);
    set_class(&mut ctx, FAR, 5, 0);
    set_class(&mut ctx, FAR + 4, 0x44, 1);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.dest(&ctx)), (3, FAR + 4, FAR + 4));
    // None of those: the nearest empty tile, up and to the left first.
    send(&mut ctx, u, TO_TILE, FAR);
    u.set_phase(&mut ctx, 0);
    set_class(&mut ctx, FAR + 4, 0, 0);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.dest(&ctx)), (3, FAR - 0x101, FAR - 0x101));
}

#[test]
fn a_full_miner_with_nowhere_to_unload_stops() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, MINER, 0);
    give(&mut ctx, u, 2, 4);
    fill_class(&mut ctx, 5);
    send(&mut ctx, u, TO_TILE, FAR);
    run(&mut ctx);
    assert!(stopped(&ctx, u));
    assert_eq!((u.phase(&ctx), u.dest(&ctx), u.tile_7e(&ctx)), (0, NONE, HERE));
    // Without a destination it does not even stop.
    let u = worker(&mut ctx, MINER, 0);
    send(&mut ctx, u, NOWHERE, NONE);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.phase(&ctx)), (5, 0));
}

#[test]
fn a_full_miner_heads_for_the_centre_of_its_building() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    let u = worker(&mut ctx, MINER, 0);
    give(&mut ctx, u, 2, 4);
    send(&mut ctx, u, TO_BUILDING, HOUSE);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.order_target(&ctx)), (3, 0x2020 + CENTRE, HOUSE));
}

#[test]
fn a_miner_goes_to_its_mine_and_enters_it() {
    let mut b = world();
    let mut ctx = b.ctx();
    set_speed_bonus(&mut ctx, MINER, 30);
    let u = worker(&mut ctx, MINER, 0);
    u.set_work_tile(&mut ctx, HERE + 2);
    run(&mut ctx);
    assert_eq!((u.tile_7e(&ctx), u.phase(&ctx)), (HERE + 2, 0));
    // On a mine image it leaves the map and works: RECHARGE less the clan's bonus.
    let u = worker(&mut ctx, MINER, 0);
    u.set_work_tile(&mut ctx, HERE);
    crate::units::footprint::occupy(&mut ctx, SLOT as u32, HERE as u32, 0, 0, 0, 0, 0);
    assert_eq!(occupant(&ctx, HERE), Some(SLOT));
    set_image(&mut ctx, HERE, 0x253);
    Footprint::at(0).set_anchor(&mut ctx, HERE);
    run(&mut ctx);
    // It counts as one more in the mine.
    assert_eq!([HERE, HERE + 1, HERE + 2].map(|t| class(&ctx, t).1), [1, 1, 0]);
    assert_eq!((u.on_map(&ctx), u.phase(&ctx), u.byte_8b(&ctx)), (0, 1, 70));
    assert_eq!(occupant(&ctx, HERE), None);
}

#[test]
fn a_miner_whose_mine_is_gone_complains_every_32_ticks_and_goes_home() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    let u = worker(&mut ctx, MINER, 0);
    u.set_work_tile(&mut ctx, HERE);
    send(&mut ctx, u, TO_TILE, FAR);
    run(&mut ctx);
    assert_eq!((u.tile_7e(&ctx), sound_of(&ctx, u)), (HERE, None), "not its tick");
    TICK_COUNTER.set(&mut ctx, 64);
    u.set_sound_flag(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!(u.tile_7e(&ctx), FAR);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (Some((0x1000, 0x100)), 0));
    // Mode 2: the middle of the building's tiles. A sound already playing goes on.
    let playing = u.sound(&ctx);
    let u = worker(&mut ctx, MINER, 0);
    u.set_sound(&mut ctx, playing);
    u.set_work_tile(&mut ctx, HERE);
    send(&mut ctx, u, TO_BUILDING, HOUSE);
    run(&mut ctx);
    assert_eq!((u.tile_7e(&ctx), u.sound(&ctx)), (0x2020, playing));
    // No destination: it stays.
    let u = worker(&mut ctx, MINER, 0);
    u.set_work_tile(&mut ctx, HERE);
    send(&mut ctx, u, NOWHERE, FAR);
    run(&mut ctx);
    assert_eq!((u.tile_7e(&ctx), u.state(&ctx)), (HERE, 5));
}

#[test]
fn only_the_list_owner_hears_the_complaint_and_only_where_it_sees() {
    let mut b = world();
    let mut ctx = b.ctx();
    TICK_COUNTER.set(&mut ctx, 64);
    let u = worker(&mut ctx, MINER, 0);
    u.set_owner(&mut ctx, OTHER);
    u.set_work_tile(&mut ctx, HERE);
    u.set_sound_flag(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (None, 1));
    u.set_owner(&mut ctx, HUMAN);
    hide(&mut ctx, HERE);
    run(&mut ctx);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (None, 1));
}

/// A miner inside the mine at [`HERE`], its work counter about to run out.
fn mining(ctx: &mut Ctx, left: u16) -> Unit {
    let u = worker(ctx, MINER, 1);
    u.set_on_map(ctx, 0);
    u.set_byte_8b(ctx, 1);
    Footprint::at(0).set_anchor(ctx, HERE);
    Footprint::at(0).set_value(ctx, left);
    u
}

#[test]
fn mining_takes_a_piece_each_time_the_counter_runs_out() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = mining(&mut ctx, 2);
    u.set_byte_8b(&mut ctx, 2);
    run(&mut ctx);
    assert_eq!((u.byte_8b(&ctx), load(&ctx, u)), (1, vec![]));
    run(&mut ctx);
    assert_eq!((u.byte_8b(&ctx), load(&ctx, u)), (0x32, vec![(2, 2)]));
    assert_eq!((Footprint::at(0).value(&ctx), image(&ctx, HERE)), (1, 0));
    // The last piece turns the mine into its used-up images, but is still taken.
    u.set_byte_8b(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!(load(&ctx, u), [(2, 2), (2, 2)]);
    assert_eq!(Footprint::at(0).value(&ctx), 0);
    assert_eq!((image(&ctx, HERE), image(&ctx, HERE + 1)), (0x1db, 0x1dc));
    assert_eq!((u.phase(&ctx), u.on_map(&ctx)), (1, 0));
}

#[test]
fn a_full_miner_gets_ready_to_leave_the_mine() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = mining(&mut ctx, 5);
    give(&mut ctx, u, 2, 4);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.on_map(&ctx)), (2, 0));
    assert_eq!(Footprint::at(0).value(&ctx), 5);
}

#[test]
fn a_used_up_mine_puts_the_miner_back_on_the_map() {
    let mut b = world();
    let mut ctx = b.ctx();
    ctx.wr8(TINT_COLOURS + HUMAN as u32, 0x21);
    let u = mining(&mut ctx, 0);
    u.set_tile_7e(&mut ctx, FAR);
    u.set_range(&mut ctx, 2);
    set_class(&mut ctx, HERE, 0, 3);
    cover_with_fog(&mut ctx, HUMAN);
    run(&mut ctx);
    assert!(stopped(&ctx, u));
    assert_eq!(class(&ctx, HERE).1, 2, "one less in the mine");
    assert_eq!((u.on_map(&ctx), u.tile_7e(&ctx), load(&ctx, u)), (1, HERE, vec![]));
    assert_eq!(occupant(&ctx, HERE), Some(SLOT));
    // It sees again, up to its range, and shows on the mini-map in the clan's colour.
    let seen = [HERE, HERE + 2, HERE + 3].map(|t| watchers(&ctx, HUMAN, t));
    assert_eq!(seen, [1, 1, 0]);
    // The fog lifts up to three tiles further than that: 0 to 5.
    assert_eq!(revealed_to(&ctx, HUMAN, HERE), 6);
    let dot = ctx.rd32(BUF_LAYER_B) + 0x10 * 64 + 0x10;
    assert_eq!(ctx.rd8(dot), 0x21);
}

#[test]
fn units_of_nobody_land_without_watching_the_map() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = mining(&mut ctx, 0);
    u.set_owner(&mut ctx, NOBODY);
    u.set_range(&mut ctx, 2);
    run(&mut ctx);
    assert_eq!((u.on_map(&ctx), occupant(&ctx, HERE)), (1, Some(SLOT)));
    assert_eq!([HUMAN, OTHER, AI].map(|c| watchers(&ctx, c, HERE)), [0, 0, 0]);
}

#[test]
fn a_miner_leaves_the_mine_once_its_tile_is_free() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, MINER, 2);
    u.set_on_map(&mut ctx, 0);
    send(&mut ctx, u, TO_TILE, FAR);
    trap(&mut ctx, u);
    run(&mut ctx);
    assert_eq!((u.on_map(&ctx), u.phase(&ctx)), (0, 2));
    free(&mut ctx);
    run(&mut ctx);
    assert_eq!((u.on_map(&ctx), u.phase(&ctx), u.tile_7e(&ctx)), (1, 3, FAR));
    // With no destination it stops next to the mine.
    let u = worker(&mut ctx, MINER, 2);
    u.set_on_map(&mut ctx, 0);
    run(&mut ctx);
    assert_eq!((u.on_map(&ctx), u.phase(&ctx)), (1, 2));
    assert!(stopped(&ctx, u));
}

/// The phase and the counter a carrier arrives with.
type Arrival = (u8, u8);

/// Where a carrier (type, phase) starts to unload: phase and counter after its arrival at a
/// building and at a tile.
const CARRIERS: [(u8, u8, Arrival, Arrival); 2] = [(MINER, 3, (4, 0x32), (4, 10)), (FARMER, 2, (3, 20), (3, 10))];

#[test]
fn a_carrier_unloads_once_it_touches_its_building() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, HERE + 1);
    for (kind, phase, arrived, _) in CARRIERS {
        let u = worker(&mut ctx, kind, phase);
        send(&mut ctx, u, TO_BUILDING, HOUSE);
        u.set_order_target(&mut ctx, HOUSE);
        // Between two tiles it has not arrived: its target is set to the building again.
        u.set_offset_y(&mut ctx, 3);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (phase, HERE + 1), "type {kind}");
        u.set_offset_y(&mut ctx, 0);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.byte_8b(&ctx)), arrived, "type {kind}");
    }
}

#[test]
fn a_carrier_at_the_wrong_place_turns_to_its_building() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, FAR);
    for (kind, phase, ..) in CARRIERS {
        let u = worker(&mut ctx, kind, phase);
        send(&mut ctx, u, TO_BUILDING, HOUSE);
        u.set_order_target(&mut ctx, HOUSE);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (phase, FAR), "type {kind}");
    }
}

#[test]
fn a_carrier_unloads_on_a_tile_near_its_destination() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, phase, _, arrived) in CARRIERS {
        set_class(&mut ctx, HERE, 0, 0);
        // Four tiles away (squared distance 16) is still too far.
        let u = worker(&mut ctx, kind, phase);
        send(&mut ctx, u, TO_TILE, HERE + 4);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (phase, HERE + 4), "type {kind}");
        // Three is near enough: the unit unloads where it stands.
        let u = worker(&mut ctx, kind, phase);
        send(&mut ctx, u, TO_TILE, HERE + 3);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.byte_8b(&ctx)), arrived, "type {kind}");
        assert_eq!(u.dest(&ctx), HERE);
        // Unless its tile does not take the pieces.
        let u = worker(&mut ctx, kind, phase);
        send(&mut ctx, u, TO_TILE, HERE + 3);
        set_class(&mut ctx, HERE, 5, 0);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (phase, HERE + 3), "type {kind}");
    }
}

#[test]
fn a_carrier_with_no_tile_left_waits_where_it_is() {
    let mut b = world();
    let mut ctx = b.ctx();
    fill_class(&mut ctx, 5);
    for (kind, phase, ..) in CARRIERS {
        let u = worker(&mut ctx, kind, phase);
        send(&mut ctx, u, TO_TILE, HERE + 3);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.dest(&ctx)), (phase, HERE, HERE + 3), "type {kind}");
        // And one without a destination does nothing.
        send(&mut ctx, u, NOWHERE, HERE + 3);
        on_the_way(&mut ctx, u, FAR);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), stepped(&ctx, u)), (phase, false), "type {kind}");
    }
}

/// (type, unloading phase, the pieces it carries, counter after a piece into a building, and onto a
/// tile).
const UNLOADERS: [(u8, u8, u16, u8, u8); 2] = [(MINER, 4, 2, 50, 10), (FARMER, 3, 1, 0x32, 10)];

#[test]
fn unloading_into_a_store_adds_one_piece_at_a_time() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, HERE + 1);
    for (kind, phase, piece, after, _) in UNLOADERS {
        stock_up(&mut ctx, HUMAN, 10, 20, 30);
        let u = worker(&mut ctx, kind, phase);
        send(&mut ctx, u, TO_BUILDING, HOUSE);
        give(&mut ctx, u, piece, 2);
        u.set_byte_8b(&mut ctx, 2);
        run(&mut ctx);
        assert_eq!((u.byte_8b(&ctx), load(&ctx, u).len()), (1, 2), "type {kind}");
        assert_eq!(stocks(&ctx, HUMAN), (10, 20, 30));
        run(&mut ctx);
        assert_eq!((u.byte_8b(&ctx), load(&ctx, u)), (after, vec![(2, piece)]), "type {kind}");
        // Piece 1 is food, 2 is stone.
        let expected = if piece == 1 { (11, 20, 30) } else { (10, 21, 30) };
        assert_eq!(stocks(&ctx, HUMAN), expected, "type {kind}");
        assert_eq!(u.phase(&ctx), phase);
    }
}

#[test]
fn unloading_on_a_tile_drops_the_whole_load_as_markers() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, phase, piece, _, after) in UNLOADERS {
        set_class(&mut ctx, HERE, 0, 0);
        let u = worker(&mut ctx, kind, phase);
        send(&mut ctx, u, TO_TILE, HERE);
        give(&mut ctx, u, piece, 3);
        u.set_byte_8b(&mut ctx, 1);
        run(&mut ctx);
        assert_eq!((u.byte_8b(&ctx), load(&ctx, u)), (after, vec![]), "type {kind}");
        assert_eq!(class(&ctx, HERE), (0x42 + piece as u8, 3), "type {kind}");
    }
}

#[test]
fn unloading_without_a_destination_keeps_the_load() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, phase, piece, ..) in UNLOADERS {
        let u = worker(&mut ctx, kind, phase);
        give(&mut ctx, u, piece, 1);
        u.set_byte_8b(&mut ctx, 1);
        run(&mut ctx);
        // The miner does not even count down.
        let counter = if kind == MINER { 1 } else { 0 };
        assert_eq!((u.byte_8b(&ctx), load(&ctx, u).len(), u.phase(&ctx)), (counter, 1, phase), "type {kind}");
    }
}

#[test]
fn an_empty_miner_goes_back_to_work() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, MINER, 4);
    send(&mut ctx, u, TO_TILE, HERE);
    u.set_byte_8b(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!(u.phase(&ctx), 5);
    u.set_work_tile(&mut ctx, FAR);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.dest_mode(&ctx)), (0, FAR, TO_TILE));
    // No mine: it stops and forgets where it unloaded.
    let u = worker(&mut ctx, MINER, 5);
    send(&mut ctx, u, TO_TILE, HERE);
    run(&mut ctx);
    assert!(stopped(&ctx, u));
    assert_eq!((u.phase(&ctx), u.dest_mode(&ctx)), (5, NOWHERE));
}

#[test]
fn a_miner_leaves_the_store_only_for_a_mine_with_something_left() {
    let mut b = world();
    let mut ctx = b.ctx();
    Footprint::at(4).set_anchor(&mut ctx, FAR);
    Footprint::at(4).set_value(&mut ctx, 1);
    let u = worker(&mut ctx, MINER, 5);
    send(&mut ctx, u, TO_BUILDING, HOUSE);
    u.set_order_target(&mut ctx, HOUSE);
    u.set_work_tile(&mut ctx, FAR);
    trap(&mut ctx, u);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.order_target(&ctx)), (5, HOUSE), "its tile is taken");
    free(&mut ctx);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.order_target(&ctx), u.tile_7e(&ctx)), (0, NONE, FAR));
    // Used up.
    Footprint::at(4).set_value(&mut ctx, 0);
    let u = worker(&mut ctx, MINER, 5);
    send(&mut ctx, u, TO_BUILDING, HOUSE);
    u.set_order_target(&mut ctx, HOUSE);
    u.set_work_tile(&mut ctx, FAR);
    run(&mut ctx);
    assert!(stopped(&ctx, u));
    assert_eq!((u.dest_mode(&ctx), u.order_target(&ctx), u.tile_7e(&ctx)), (NOWHERE, NONE, HERE));
}

// Type 6, the picker.

#[test]
fn a_picker_takes_one_marker_and_stops() {
    let mut b = world();
    let mut ctx = b.ctx();
    for marker in [0x42, 0x36] {
        let u = worker(&mut ctx, PICKER, 1);
        set_class(&mut ctx, HERE, marker, 3);
        run(&mut ctx);
        assert_eq!((class(&ctx, HERE), load(&ctx, u)), ((marker, 2), vec![(2, 0)]));
        assert!(stopped(&ctx, u));
    }
    // Another marker is not for it.
    let u = worker(&mut ctx, PICKER, 1);
    set_class(&mut ctx, HERE, 0x43, 3);
    run(&mut ctx);
    assert_eq!((class(&ctx, HERE), u.state(&ctx)), ((0x43, 3), 5));
}

#[test]
fn a_picker_that_returns_is_hungry_and_has_no_work() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, PICKER, 2);
    u.set_work_tile(&mut ctx, FAR);
    on_the_way(&mut ctx, u, FAR);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.rations(&ctx), u.work_tile(&ctx)), (5, 4, FAR));
    u.set_tile_7e(&mut ctx, HERE);
    run(&mut ctx);
    assert!(stopped(&ctx, u));
    assert_eq!((u.rations(&ctx), u.work_tile(&ctx)), (0, NONE));
}

// Types 5 and 0xd, which gather from tiles.

#[test]
fn gatherers_start_work_on_a_tile_of_their_class() {
    let mut b = world();
    let mut ctx = b.ctx();
    for kind in [FARMER, HARVESTER] {
        set_speed_bonus(&mut ctx, kind, 40);
        for (c, starts) in [(0x1c, false), (0x1d, true), (0x34, true), (0x35, false)] {
            set_class(&mut ctx, HERE, c, 0);
            let u = worker(&mut ctx, kind, 0);
            u.set_frame(&mut ctx, 3);
            run(&mut ctx);
            assert_eq!(u.phase(&ctx) == 1, starts, "type {kind:#x}, class {c:#x}");
            if starts {
                assert_eq!((u.byte_8b(&ctx), u.frame(&ctx)), (60, 0));
            }
        }
    }
}

#[test]
fn gatherers_look_for_a_free_tile_of_their_class_nearby() {
    let mut b = world();
    let mut ctx = b.ctx();
    // The nearest one is taken.
    set_class(&mut ctx, HERE + 2, 0x1e, 0);
    block(&mut ctx, HERE + 2);
    set_class(&mut ctx, HERE + 0x400, 0x1e, 0);
    for kind in [FARMER, HARVESTER] {
        let u = worker(&mut ctx, kind, 0);
        run(&mut ctx);
        let to = HERE + 0x400;
        assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.work_tile(&ctx)), (0, to, to), "type {kind:#x}");
        assert_eq!(sound_of(&ctx, u), None);
    }
}

#[test]
fn a_harvester_with_no_field_nearby_complains_and_stops() {
    let mut b = world();
    let mut ctx = b.ctx();
    // Five tiles away is out of its reach.
    set_class(&mut ctx, HERE + 5, 0x1e, 0);
    let u = worker(&mut ctx, HARVESTER, 0);
    run(&mut ctx);
    assert!(stopped(&ctx, u));
    assert_eq!((sound_of(&ctx, u), u.work_tile(&ctx)), (Some((0x1000, 0x100)), NONE));
}

#[test]
fn a_farmer_with_no_field_nearby_complains_and_goes_home() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    for (mode, dest, to) in [(TO_TILE, FAR, FAR), (TO_BUILDING, HOUSE, 0x2020 + CENTRE)] {
        let u = worker(&mut ctx, FARMER, 0);
        send(&mut ctx, u, mode, dest);
        run(&mut ctx);
        assert_eq!((u.state(&ctx), u.tile_7e(&ctx), u.dest_mode(&ctx)), (2, to, NOWHERE));
        assert_eq!(sound_of(&ctx, u), Some((0x1000, 0x100)));
    }
    let u = worker(&mut ctx, FARMER, 0);
    run(&mut ctx);
    assert_eq!((u.state(&ctx), u.tile_7e(&ctx)), (5, HERE));
}

#[test]
fn a_full_farmer_starts_the_work_phase_at_once() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = worker(&mut ctx, FARMER, 0);
    give(&mut ctx, u, 1, 4);
    on_the_way(&mut ctx, u, FAR);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.byte_8b(&ctx), u.tile_7e(&ctx)), (1, 100, FAR));
}

#[test]
fn gathering_animates_until_the_counter_runs_out() {
    let mut b = world();
    let mut ctx = b.ctx();
    for kind in [FARMER, HARVESTER] {
        set_class(&mut ctx, HERE, 0x20, 0);
        let u = worker(&mut ctx, kind, 1);
        u.set_byte_8b(&mut ctx, 9);
        u.set_frame(&mut ctx, 3);
        u.set_frame_delay(&mut ctx, 2);
        run(&mut ctx);
        assert_eq!((u.frame(&ctx), u.byte_8b(&ctx)), (3, 8));
        run(&mut ctx);
        assert_eq!((u.frame(&ctx), u.byte_8b(&ctx)), (0, 7), "four frames, then the first again");
        assert_eq!((load(&ctx, u).len(), class(&ctx, HERE).0), (0, 0x20));
    }
}

#[test]
fn gatherers_take_a_piece_and_move_to_the_next_tile() {
    let mut b = world();
    let mut ctx = b.ctx();
    // The only other field: within reach of every random tile around the unit.
    set_class(&mut ctx, HERE + 1, 0x1e, 0);
    for kind in [FARMER, HARVESTER] {
        // The two last classes wear down by ten, the others vanish.
        for (before, after) in [(0x20, 0), (0x33, 0x29)] {
            set_class(&mut ctx, HERE, before, 0);
            block(&mut ctx, HERE);
            let u = worker(&mut ctx, kind, 1);
            u.set_byte_8b(&mut ctx, 1);
            u.set_frame(&mut ctx, 2);
            if after != 0 {
                // Its own tile still counts as a field: leave only that one.
                set_class(&mut ctx, HERE + 1, 0, 0);
            }
            run(&mut ctx);
            assert_eq!((class(&ctx, HERE).0, load(&ctx, u)), (after, vec![(2, 1)]), "type {kind:#x}");
            let to = if after != 0 { HERE } else { HERE + 1 };
            assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.work_tile(&ctx)), (0, to, to), "type {kind:#x}");
            assert_eq!(u.frame(&ctx), 0);
            set_class(&mut ctx, HERE + 1, 0x1e, 0);
        }
    }
}

#[test]
fn a_farmer_with_the_clan_bonus_takes_two_pieces_if_they_fit() {
    let mut b = world();
    let mut ctx = b.ctx();
    clan_entry(HUMAN as u32, FARMER as u32).set_bc(&mut ctx, 1);
    for (slots, pieces) in [(4, 2), (1, 1)] {
        let u = worker(&mut ctx, FARMER, 1);
        u.set_list_slots(&mut ctx, slots);
        u.set_byte_8b(&mut ctx, 1);
        run(&mut ctx);
        assert_eq!(load(&ctx, u).len(), pieces);
    }
}

#[test]
fn a_full_farmer_carries_its_load_to_the_building() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    let u = worker(&mut ctx, FARMER, 1);
    give(&mut ctx, u, 1, 4);
    send(&mut ctx, u, TO_BUILDING, HOUSE);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.order_target(&ctx)), (2, 0x2020, HOUSE));
    // No building set.
    let u = worker(&mut ctx, FARMER, 1);
    give(&mut ctx, u, 1, 4);
    send(&mut ctx, u, TO_BUILDING, NONE);
    run(&mut ctx);
    assert!(stopped(&ctx, u));
    assert_eq!(u.phase(&ctx), 1);
}

#[test]
fn a_full_harvester_opens_the_mill_and_drives_beside_it() {
    let mut b = world();
    let mut ctx = b.ctx();
    let mill = build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    let u = worker(&mut ctx, HARVESTER, 1);
    give(&mut ctx, u, 1, 4);
    send(&mut ctx, u, TO_BUILDING, HOUSE);
    run(&mut ctx);
    // Two columns right of the centre, one row up.
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.order_target(&ctx)), (2, 0x2020 + CENTRE - 0xfe, HOUSE));
    assert_eq!(mill.training_active(&ctx), 1);
}

/// The class a full gatherer looks for when its destination tile does not take the load itself.
#[test]
fn a_full_gatherer_carries_its_load_to_a_food_tile() {
    let mut b = world();
    let mut ctx = b.ctx();
    for kind in [FARMER, HARVESTER] {
        let full = |ctx: &mut Ctx| {
            let u = worker(ctx, kind, 1);
            u.set_load_count(ctx, 4);
            send(ctx, u, TO_TILE, FAR);
            u
        };
        set_class(&mut ctx, FAR, 0, 0);
        let u = full(&mut ctx);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.dest(&ctx)), (2, FAR, FAR), "type {kind:#x}");
        // The tile is something else: food markers nearby, else any empty tile.
        set_class(&mut ctx, FAR, 5, 0);
        set_class(&mut ctx, FAR + 4, 0x43, 1);
        let u = full(&mut ctx);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.dest(&ctx)), (2, FAR + 4, FAR + 4), "type {kind:#x}");
        set_class(&mut ctx, FAR + 4, 0, 0);
        let u = full(&mut ctx);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), u.dest(&ctx)), (2, FAR - 0x101), "type {kind:#x}");
        // The harvester asks for class 1 where the farmer asks for food (0x43): only it takes this tile.
        set_class(&mut ctx, FAR, 1, 0);
        let u = full(&mut ctx);
        run(&mut ctx);
        let to = if kind == HARVESTER { FAR } else { FAR - 0x101 };
        assert_eq!((u.phase(&ctx), u.dest(&ctx)), (2, to), "type {kind:#x}");
    }
}

#[test]
fn a_full_gatherer_with_nowhere_to_go_stops() {
    let mut b = world();
    let mut ctx = b.ctx();
    fill_class(&mut ctx, 5);
    for kind in [FARMER, HARVESTER] {
        for mode in [NOWHERE, TO_TILE] {
            let u = worker(&mut ctx, kind, 1);
            u.set_load_count(&mut ctx, 4);
            u.set_tile_7c(&mut ctx, HERE + 1);
            send(&mut ctx, u, mode, FAR);
            run(&mut ctx);
            assert!(stopped(&ctx, u), "type {kind:#x} mode {mode}");
            // The harvester also gives up its target tile for the one it is rolling onto.
            let to = if kind == HARVESTER { HERE + 1 } else { HERE };
            assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (1, to), "type {kind:#x} mode {mode}");
        }
    }
}

#[test]
fn a_harvester_parks_beside_the_mill_and_turns_to_it() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    let u = worker(&mut ctx, HARVESTER, 2);
    send(&mut ctx, u, TO_BUILDING, HOUSE);
    u.set_order_target(&mut ctx, HOUSE);
    run(&mut ctx);
    let place = 0x2020 + CENTRE - 0xfe;
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, place));
    u.set_tile(&mut ctx, place);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.facing_want(&ctx), u.byte_8b(&ctx)), (3, 9, 50));
}

#[test]
fn a_harvester_unloads_when_it_faces_a_fully_raised_mill() {
    let mut b = world();
    let mut ctx = b.ctx();
    let mill = build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    let u = worker(&mut ctx, HARVESTER, 3);
    u.set_order_target(&mut ctx, HOUSE);
    u.set_facing_want(&mut ctx, 9);
    u.set_facing(&mut ctx, 8);
    u.set_turn_delay(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!((u.facing(&ctx), mill.level_rising(&ctx), u.phase(&ctx)), (9, 0, 3));
    mill.set_level(&mut ctx, 0xe);
    run(&mut ctx);
    assert_eq!((mill.level_rising(&ctx), u.phase(&ctx)), (1, 3));
    mill.set_level(&mut ctx, 0xf);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.byte_8b(&ctx)), (4, 50));
}

#[test]
fn a_harvester_delivers_to_a_tile_or_right_beside_it() {
    let mut b = world();
    let mut ctx = b.ctx();
    let carry = |ctx: &mut Ctx, dest: u16| {
        let u = worker(ctx, HARVESTER, 2);
        send(ctx, u, TO_TILE, dest);
        run(ctx);
        u
    };
    // Free and elsewhere, even next to it: go there.
    let u = carry(&mut ctx, HERE + 3);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, HERE + 3));
    // There.
    let u = carry(&mut ctx, HERE);
    assert_eq!((u.phase(&ctx), u.byte_8b(&ctx), u.dest(&ctx)), (4, 10, HERE));
    // Taken: near enough is good enough, further away it waits.
    block(&mut ctx, HERE + 3);
    let u = carry(&mut ctx, HERE + 3);
    assert_eq!((u.phase(&ctx), u.byte_8b(&ctx), u.dest(&ctx)), (4, 10, HERE));
    block(&mut ctx, HERE + 4);
    let u = carry(&mut ctx, HERE + 4);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.dest(&ctx)), (2, HERE, HERE + 4));
    // Nowhere to go.
    let u = worker(&mut ctx, HARVESTER, 2);
    run(&mut ctx);
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx)), (2, HERE));
}

#[test]
fn a_harvester_unloads_piece_by_piece() {
    let mut b = world();
    let mut ctx = b.ctx();
    build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    stock_up(&mut ctx, HUMAN, 10, 20, 30);
    let u = worker(&mut ctx, HARVESTER, 4);
    send(&mut ctx, u, TO_BUILDING, HOUSE);
    give(&mut ctx, u, 1, 2);
    u.set_byte_8b(&mut ctx, 2);
    run(&mut ctx);
    assert_eq!((u.byte_8b(&ctx), stocks(&ctx, HUMAN)), (1, (10, 20, 30)));
    run(&mut ctx);
    assert_eq!((u.byte_8b(&ctx), stocks(&ctx, HUMAN)), (50, (11, 20, 30)));
    assert_eq!(load(&ctx, u), [(2, 1)]);
    // Onto a tile: all at once.
    send(&mut ctx, u, TO_TILE, HERE);
    u.set_byte_8b(&mut ctx, 1);
    give(&mut ctx, u, 1, 1);
    run(&mut ctx);
    assert_eq!((load(&ctx, u), class(&ctx, HERE)), (vec![], (0x43, 2)));
    // Without a destination the pieces stay on board.
    let u = worker(&mut ctx, HARVESTER, 4);
    send(&mut ctx, u, NOWHERE, NONE);
    give(&mut ctx, u, 1, 1);
    u.set_byte_8b(&mut ctx, 1);
    run(&mut ctx);
    assert_eq!((load(&ctx, u).len(), u.phase(&ctx)), (1, 4));
}

#[test]
fn an_empty_harvester_releases_the_mill_and_goes_back() {
    let mut b = world();
    let mut ctx = b.ctx();
    let mill = build(&mut ctx, HOUSE, HUMAN, 3, 0x2020);
    let state = |ctx: &Ctx, m: Building| (m.level_rising(ctx), m.training_active(ctx));
    set_flag_75(&mut ctx, HOUSE, 1);
    mill.set_training_active(&mut ctx, 1);
    // Unloaded onto a tile: the building is not its concern.
    let u = worker(&mut ctx, HARVESTER, 4);
    send(&mut ctx, u, TO_TILE, HERE);
    u.set_order_target(&mut ctx, HOUSE);
    run(&mut ctx);
    assert!(stopped(&ctx, u), "no field to go back to");
    assert_eq!((state(&ctx, mill), u.order_target(&ctx)), ((1, 1), HOUSE));
    let u = worker(&mut ctx, HARVESTER, 4);
    send(&mut ctx, u, TO_BUILDING, HOUSE);
    u.set_order_target(&mut ctx, HOUSE);
    u.set_work_tile(&mut ctx, FAR);
    run(&mut ctx);
    assert_eq!((state(&ctx, mill), u.order_target(&ctx)), ((0, 0), NONE));
    assert_eq!((u.phase(&ctx), u.tile_7e(&ctx), u.state(&ctx)), (0, FAR, 5));
}

#[test]
fn an_empty_farmer_goes_back_to_its_field_or_stops() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (work_tile, phase) in [(FAR, 0), (NONE, 3)] {
        let u = worker(&mut ctx, FARMER, 3);
        send(&mut ctx, u, TO_TILE, HERE);
        u.set_work_tile(&mut ctx, work_tile);
        u.set_byte_8b(&mut ctx, 1);
        run(&mut ctx);
        assert_eq!((u.phase(&ctx), stopped(&ctx, u)), (phase, work_tile == NONE));
        assert_eq!(u.tile_7e(&ctx), if work_tile == NONE { HERE } else { FAR });
    }
}
