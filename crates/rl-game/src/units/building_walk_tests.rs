use super::building_walk::*;
use super::footprint::occupy;
use super::test_world::*;
use crate::layout::TICK_COUNTER;
use crate::layout::ai::Squad;
use crate::layout::buildings::{Building, BuildingFootprint, BuildingType, EXTENT_ADJUST, OWNER_UNDER_CONSTRUCTION};
use crate::layout::players::player;
use crate::layout::units::{SELECTED_UNIT, Unit, UnitStats};
use crate::port::{Ctx, Mem};

const SLOT: u16 = 1;
const MATE: u16 = 2;
const HERE: u16 = 0x1010;
const FAR: u16 = 0x3030;
/// A building away from [`HERE`], and the one that touches it (its first tile is below and to
/// the right of [`HERE`]).
const HOUSE: u16 = 3;
const HOUSE_TILE: u16 = 0x2020;
const DOOR_TILE: u16 = 0x1111;

const SOLDIER: u8 = 0;
/// The healer and the builder, who repairs too.
const HEALER: u8 = 6;
const BUILDER: u8 = 7;
/// What a unit becomes when it moves into a building.
const RESIDENT: u8 = 9;
const ENVOY: u8 = 0xa;
const TRUCK: u8 = 0xb;
const MINELAYER: u8 = 0xe;
const FLYER: u8 = 0x10;

/// The volume of a sound at [`HERE`] with the view at the top left, for a unit on no list.
const LOUDNESS: u32 = 0x32;

/// A selected human unit at [`HERE`] in state `state`, with its place marked on the map.
fn unit_in(ctx: &mut Ctx, kind: u8, state: u8) -> Unit {
    let u = put(ctx, SLOT, HUMAN, kind, HERE);
    occupy(ctx, SLOT as u32, HERE as u32, 0, 0, 0, 0, 0);
    u.set_state(ctx, state);
    u.set_order_state(ctx, 4);
    SELECTED_UNIT.set(ctx, SLOT);
    u
}

/// The unit went idle and dropped the selection.
fn stopped(ctx: &Ctx, u: Unit) -> bool {
    (u.state(ctx), SELECTED_UNIT.get(ctx), u.on_map(ctx)) == (7, NONE, 1)
}

/// The unit left the map for `tile` in state `state`.
fn gone_in(ctx: &Ctx, u: Unit, state: u8, tile: u16) -> bool {
    assert_eq!(occupant(ctx, HERE), None);
    (u.state(ctx), u.on_map(ctx), u.list_flag(ctx), u.tile(ctx), u.next_tile(ctx)) == (state, 0, 0, tile, tile)
}

/// The unit has a new goal and starts towards it afresh, no longer selected.
fn heads_for(ctx: &Ctx, u: Unit, tile: u16) -> bool {
    (u.goal(ctx), u.order_state(ctx), SELECTED_UNIT.get(ctx)) == (tile, 0, NONE)
}

fn set_waypoints(ctx: &mut Ctx, u: Unit, tiles: &[u16]) {
    for (i, &t) in (0..).zip(tiles) {
        u.set_waypoints(ctx, i, t);
    }
    u.set_waypoint_count(ctx, tiles.len() as u16);
}

fn waypoints(ctx: &Ctx, u: Unit) -> Vec<u16> {
    (0..u.waypoint_count(ctx) as u32).map(|i| u.waypoints(ctx, i)).collect()
}

// Following a unit.

#[test]
fn a_follower_walks_after_its_leader() {
    let mut b = world();
    let mut ctx = b.ctx();
    let leader = put(&mut ctx, MATE, HUMAN, TRUCK, 0x1020);
    leader.set_next_tile(&mut ctx, 0x1120);
    // With a way to go it goes on.
    let u = unit_in(&mut ctx, SOLDIER, 0xc);
    u.set_target(&mut ctx, MATE);
    on_the_way(&mut ctx, u, FAR);
    follow_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u) && u.goal(&ctx) == FAR);
    // Without one it takes the tile the leader moves to, and starts at once.
    let u = unit_in(&mut ctx, SOLDIER, 0xc);
    u.set_target(&mut ctx, MATE);
    follow_step(&mut ctx, SLOT);
    assert!(heads_for(&ctx, u, 0x1120));
    assert_eq!(u.next_tile(&ctx), 0x1111);
}

#[test]
fn a_follower_gets_into_its_leader() {
    let mut b = world();
    let mut ctx = b.ctx();
    for kind in [SOLDIER, ENVOY, 0x19] {
        let leader = put(&mut ctx, MATE, HUMAN, TRUCK, 0x1012);
        leader.set_next_tile(&mut ctx, 0x1013);
        let u = unit_in(&mut ctx, kind, 0xc);
        u.set_target(&mut ctx, MATE);
        u.set_list_flag(&mut ctx, 1);
        follow_step(&mut ctx, SLOT);
        assert!(gone_in(&ctx, u, 0xe, 0x1013), "type {kind:#x}");
        assert_eq!((u.goal(&ctx), load(&ctx, leader)), (0x1013, vec![(1, SLOT)]));
    }
}

#[test]
fn a_follower_that_cannot_get_in_stops() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (what, kind, state, room) in
        [("full", TRUCK, 7, 0), ("dying", TRUCK, 4, 4), ("gone", TRUCK, 0, 4), ("a walker", SOLDIER, 7, 4)]
    {
        let leader = put(&mut ctx, MATE, HUMAN, kind, 0x1011);
        leader.set_list_slots(&mut ctx, room);
        leader.set_state(&mut ctx, state);
        let u = unit_in(&mut ctx, SOLDIER, 0xc);
        u.set_target(&mut ctx, MATE);
        follow_step(&mut ctx, SLOT);
        assert!(stopped(&ctx, u), "{what}");
        assert_eq!((load(&ctx, leader), occupant(&ctx, HERE)), (vec![], Some(SLOT)));
    }
}

#[test]
fn vehicles_follow_nobody() {
    let mut b = world();
    let mut ctx = b.ctx();
    put(&mut ctx, MATE, HUMAN, TRUCK, 0x1011);
    for kind in [TRUCK, 0x12, 0x18] {
        let u = unit_in(&mut ctx, kind, 0xc);
        u.set_target(&mut ctx, MATE);
        on_the_way(&mut ctx, u, FAR);
        follow_step(&mut ctx, SLOT);
        assert_eq!((u.counter(&ctx), u.state(&ctx)), (0, 0xc), "type {kind:#x}");
    }
}

// The mine layer.

#[test]
fn a_mine_layer_walks_to_its_tile_and_starts() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = unit_in(&mut ctx, MINELAYER, 0x16);
    u.set_work_tile(&mut ctx, HERE);
    on_the_way(&mut ctx, u, FAR);
    enter_tile_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u));
    for (x, y) in [(1, 0), (0, 1)] {
        on_the_way(&mut ctx, u, HERE);
        u.set_offset_x(&mut ctx, x);
        u.set_offset_y(&mut ctx, y);
        enter_tile_step(&mut ctx, SLOT);
        assert!(stepped(&ctx, u) && u.phase(&ctx) == 0, "not in the middle of the tile yet");
    }
    let u = unit_in(&mut ctx, MINELAYER, 0x16);
    u.set_work_tile(&mut ctx, HERE);
    u.set_frame(&mut ctx, 3);
    u.set_frame_ticks(&mut ctx, 3);
    enter_tile_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.counter(&ctx), u.frame(&ctx), u.frame_ticks(&ctx)), (1, 0x14, 0, 0));
    // No other type does this, and there is no third phase.
    for (kind, phase) in [(TRUCK, 0), (0xf, 1), (MINELAYER, 2)] {
        let u = unit_in(&mut ctx, kind, 0x16);
        u.set_work_tile(&mut ctx, HERE);
        u.set_phase(&mut ctx, phase);
        u.set_counter(&mut ctx, 5);
        enter_tile_step(&mut ctx, SLOT);
        assert_eq!((u.phase(&ctx), u.counter(&ctx), u.state(&ctx)), (phase, 5, 0x16));
    }
}

#[test]
fn a_mine_layer_off_its_tile_takes_the_next_one_while_it_has_mines() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (mines, queue) in [(0, vec![0x1015, 0x1016]), (3, vec![])] {
        let u = unit_in(&mut ctx, MINELAYER, 0x16);
        u.set_byte_da(&mut ctx, mines);
        set_waypoints(&mut ctx, u, &queue);
        enter_tile_step(&mut ctx, SLOT);
        assert!(stopped(&ctx, u));
        assert_eq!((u.order_state(&ctx), waypoints(&ctx, u)), (0, queue));
    }
    let u = unit_in(&mut ctx, MINELAYER, 0x10);
    u.set_byte_da(&mut ctx, 3);
    u.set_order_target(&mut ctx, HOUSE);
    set_waypoints(&mut ctx, u, &[0x1015, 0x1016, 0x1017]);
    // The word after the queue: the original moves it along too.
    u.set_waypoints(&mut ctx, 3, 0x7777);
    enter_tile_step(&mut ctx, SLOT);
    assert!(heads_for(&ctx, u, 0x1015));
    assert_eq!((u.state(&ctx), u.work_tile(&ctx), u.order_target(&ctx)), (0x16, 0x1015, HOUSE));
    assert_eq!((waypoints(&ctx, u), u.waypoints(&ctx, 2)), (vec![0x1016, 0x1017], 0x7777));
}

/// A mine layer at work with `counter` ticks to go.
fn laying(ctx: &mut Ctx, counter: u8, mines: u8) -> Unit {
    let u = unit_in(ctx, MINELAYER, 0x16);
    u.set_phase(ctx, 1);
    u.set_counter(ctx, counter);
    u.set_byte_da(ctx, mines);
    u.set_work_tile(ctx, HERE);
    set_class(ctx, HERE, 0, 0);
    u
}

#[test]
fn a_mine_is_laid_in_the_first_tick_of_the_work() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (counter, mines, laid, left) in [(0x14, 3, true, 2), (0x14, 0, true, 0), (0x13, 3, false, 3)] {
        let u = laying(&mut ctx, counter, mines);
        u.set_owner(&mut ctx, OTHER);
        enter_tile_step(&mut ctx, SLOT);
        assert_eq!(class(&ctx, HERE), if laid { (0x46, OTHER) } else { (0, 0) });
        assert_eq!((u.counter(&ctx), u.byte_da(&ctx), u.phase(&ctx)), (counter - 1, left, 1));
        assert_eq!(sound_of(&ctx, u), laid.then_some((0x2300, LOUDNESS)));
    }
    hide(&mut ctx, HERE);
    let u = laying(&mut ctx, 0x14, 1);
    enter_tile_step(&mut ctx, SLOT);
    assert_eq!((class(&ctx, HERE), sound_of(&ctx, u)), ((0x46, HUMAN), None));
}

#[test]
fn a_mine_layer_goes_on_to_the_next_tile_or_back() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = laying(&mut ctx, 1, 0);
    u.set_next_tile(&mut ctx, 0x1011);
    enter_tile_step(&mut ctx, SLOT);
    assert!(stopped(&ctx, u) && heads_for(&ctx, u, 0x1011));
    // Its mines are not counted here, only on the way.
    let u = laying(&mut ctx, 1, 0);
    set_waypoints(&mut ctx, u, &[0x1015]);
    enter_tile_step(&mut ctx, SLOT);
    assert!(heads_for(&ctx, u, 0x1015));
    assert_eq!((u.state(&ctx), u.phase(&ctx), u.work_tile(&ctx), u.waypoint_count(&ctx)), (0x16, 0, 0x1015, 0));
}

// The builder.

/// A builder sent to found a building of type `kind` at `site`, standing at [`HERE`].
fn builder(ctx: &mut Ctx, kind: u8, site: u16) -> Unit {
    let u = unit_in(ctx, BUILDER, 0xb);
    u.set_site_kind(ctx, kind);
    u.set_work_tile(ctx, site);
    u.set_frame(ctx, 3);
    u.set_frame_ticks(ctx, 3);
    u
}

/// The builder forgot its site and stopped.
fn gave_up(ctx: &Ctx, u: Unit) -> bool {
    let forgot = (u.site_kind(ctx), u.work_tile(ctx), u.order_target(ctx)) == (0xff, NONE, NONE);
    stopped(ctx, u) && forgot && (u.phase(ctx), u.order_state(ctx)) == (0, 0)
}

/// The record a new building gets.
const NEW: u16 = 0;

/// A size and a price (food, stone) for a building type.
fn building_type(ctx: &mut Ctx, kind: u8, size: u16, food: u16) {
    let fp = BuildingFootprint::at(kind as u32);
    fp.set_width(ctx, size);
    fp.set_height(ctx, size);
    BuildingType::at(kind as u32).set_field_08(ctx, food);
    BuildingType::at(kind as u32).set_build_time(ctx, 10);
}

#[test]
fn a_builder_walks_to_its_site() {
    let mut b = world();
    let mut ctx = b.ctx();
    wall_types(&mut ctx);
    for kind in [2, WALL, GATE] {
        let u = builder(&mut ctx, kind, 0x1015);
        on_the_way(&mut ctx, u, 0x1015);
        builder_step(&mut ctx, SLOT);
        assert!(stepped(&ctx, u), "type {kind:#x}");
        // Between two tiles, for a wall next to its place.
        for (x, y) in [(1, 0), (0, 1)] {
            let u = builder(&mut ctx, kind, if kind == 2 { HERE } else { 0x1011 });
            on_the_way(&mut ctx, u, HERE);
            u.set_offset_x(&mut ctx, x);
            u.set_offset_y(&mut ctx, y);
            builder_step(&mut ctx, SLOT);
            assert!(stepped(&ctx, u) && u.phase(&ctx) == 0, "type {kind:#x}");
        }
    }
    // Not a builder; no such phase; neither of its two states.
    for (kind, phase, state) in [(HEALER, 0, 0xb), (BUILDER, 2, 0xb), (BUILDER, 0, 5)] {
        let u = builder(&mut ctx, 2, 0x1015);
        u.set_kind(&mut ctx, kind);
        u.set_phase(&mut ctx, phase);
        u.set_state(&mut ctx, state);
        on_the_way(&mut ctx, u, 0x1015);
        builder_step(&mut ctx, SLOT);
        assert_eq!((u.counter(&ctx), u.phase(&ctx), u.state(&ctx)), (0, phase, state));
    }
}

#[test]
fn a_builder_founds_the_building_where_it_stands() {
    // The builder ends up at its upper left corner, or for the type 0x11 its left neighbour.
    for (kind, size, tile, clan, facing) in [(2, 2, HERE, OWNER_UNDER_CONSTRUCTION, 3), (0x11, 1, HERE + 1, HUMAN, 7)] {
        let mut b = world();
        let mut ctx = b.ctx();
        building_type(&mut ctx, kind, size, 10);
        stock_up(&mut ctx, HUMAN, 30, 0, 0);
        let u = builder(&mut ctx, kind, HERE);
        builder_step(&mut ctx, SLOT);
        assert_eq!((u.phase(&ctx), u.counter(&ctx), u.order_target(&ctx)), (1, 0x14, NEW));
        assert_eq!((u.frame(&ctx), u.frame_ticks(&ctx), u.facing_want(&ctx)), (0, 0, facing));
        let site = Building::at(NEW as u32);
        assert_eq!((site.kind(&ctx), site.tile(&ctx), site.owner(&ctx), site.state(&ctx)), (kind, tile, clan, 2));
        assert_eq!(stocks(&ctx, HUMAN).0, 20);
        assert_eq!((u.state(&ctx), SELECTED_UNIT.get(&ctx)), (0xb, SLOT));
    }
}

#[test]
fn a_builder_without_the_means_stops() {
    let mut b = world();
    let mut ctx = b.ctx();
    building_type(&mut ctx, 2, 2, 10);
    stock_up(&mut ctx, HUMAN, 9, 0, 0);
    let u = builder(&mut ctx, 2, HERE);
    builder_step(&mut ctx, SLOT);
    assert!(stopped(&ctx, u));
    assert_eq!((u.phase(&ctx), Building::at(0).state(&ctx), u.site_kind(&ctx)), (0, 0, 2));
}

#[test]
fn a_builder_waits_for_its_site_to_be_cleared() {
    let mut b = world();
    let mut ctx = b.ctx();
    building_type(&mut ctx, 2, 2, 0);
    block(&mut ctx, 0x1111);
    let u = builder(&mut ctx, 2, HERE);
    builder_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.state(&ctx), u.work_tile(&ctx), Building::at(0).state(&ctx)), (0, 0xb, HERE, 0));
    // With no building to found it waits as well.
    crate::map::tiles::tile_flags_clear(&mut ctx, 0x1111, 1);
    u.set_site_kind(&mut ctx, 0xff);
    builder_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.state(&ctx)), (0, 0xb));
}

#[test]
fn a_builder_that_ends_up_elsewhere_gives_up() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = builder(&mut ctx, 2, 0x1011);
    u.set_order_target(&mut ctx, HOUSE);
    set_waypoints(&mut ctx, u, &[0x1015]);
    builder_step(&mut ctx, SLOT);
    assert!(gave_up(&ctx, u));
}

#[test]
fn a_wall_is_built_from_the_next_tile() {
    for (kind, class) in [(WALL, 0xfe), (GATE, 0xfd)] {
        let mut b = world();
        let mut ctx = b.ctx();
        wall_types(&mut ctx);
        if kind == GATE {
            // A gate replaces a piece of a wall of the clan, between two others.
            for (id, t) in [(0, 0x1110), (1, 0x1111), (2, 0x1112)] {
                wall(&mut ctx, id, HUMAN, t);
            }
        }
        let u = builder(&mut ctx, kind, 0x1111);
        builder_step(&mut ctx, SLOT);
        assert_eq!((u.phase(&ctx), u.facing_want(&ctx)), (1, 0xb), "type {kind:#x}");
        let site = Building::at(u.order_target(&ctx) as u32);
        assert_eq!((site.kind(&ctx), site.tile(&ctx), site.owner(&ctx)), (kind, 0x1111, HUMAN));
        assert_eq!(super::test_world::class(&ctx, 0x1111).0, class);
        assert_eq!(Building::at(1).state(&ctx), 0, "the piece of wall is gone");
    }
}

#[test]
fn a_builder_steps_off_the_tile_of_its_wall() {
    let mut b = world();
    let mut ctx = b.ctx();
    wall_types(&mut ctx);
    for kind in [WALL, GATE] {
        let u = builder(&mut ctx, kind, HERE);
        builder_step(&mut ctx, SLOT);
        // The first free neighbour is the upper left one; it sets off at once.
        assert!(heads_for(&ctx, u, 0x0f0f));
        assert_eq!((u.next_tile(&ctx), u.phase(&ctx)), (0x0f0f, 0));
        super::footprint::vacate(&mut ctx, SLOT as u32, 0x0f0f, 0, 0, 0, 0, 0);
    }
    // Hemmed in it stays.
    for t in [0x0f0f, 0x0f10, 0x0f11, 0x100f, 0x1011, 0x110f, 0x1110, 0x1111] {
        block(&mut ctx, t);
    }
    let u = builder(&mut ctx, WALL, HERE);
    on_the_way(&mut ctx, u, HERE);
    builder_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u) && u.goal(&ctx) == HERE);
}

#[test]
fn a_blocked_piece_of_wall_is_left_out() {
    let mut b = world();
    let mut ctx = b.ctx();
    wall_types(&mut ctx);
    block(&mut ctx, 0x1011);
    let u = builder(&mut ctx, WALL, 0x1011);
    u.set_order_target(&mut ctx, HOUSE);
    set_waypoints(&mut ctx, u, &[0x1012, 0x1013, 0x1014]);
    u.set_waypoints(&mut ctx, 3, 0x7777);
    builder_step(&mut ctx, SLOT);
    assert!(heads_for(&ctx, u, 0x1012));
    assert_eq!((u.state(&ctx), u.work_tile(&ctx), u.order_target(&ctx)), (0xb, 0x1012, NONE));
    // Here the shift stops at the end of the queue.
    assert_eq!((waypoints(&ctx, u), u.waypoints(&ctx, 2)), (vec![0x1013, 0x1014], 0x1014));
    // After the last piece it gives up.
    let u = builder(&mut ctx, WALL, 0x1011);
    builder_step(&mut ctx, SLOT);
    assert!(gave_up(&ctx, u));
    // For a gate with no wall under it, it waits.
    let u = builder(&mut ctx, GATE, 0x1011);
    set_waypoints(&mut ctx, u, &[0x1012]);
    builder_step(&mut ctx, SLOT);
    assert_eq!((u.state(&ctx), u.phase(&ctx), u.work_tile(&ctx), u.waypoint_count(&ctx)), (0xb, 0, 0x1011, 1));
}

/// The building at `tile`, 10 units of work from the start to the end, `done` of them done.
fn site(ctx: &mut Ctx, kind: u8, tile: u16, done: u16) -> Building {
    let h = build(ctx, HOUSE, HUMAN, kind, tile);
    h.set_state(ctx, 2);
    BuildingType::at(kind as u32).set_build_time(ctx, 10);
    h.set_progress(ctx, done);
    h.set_alternate_progress(ctx, 0);
    h
}

#[test]
fn a_builder_goes_to_a_building_to_repair_it() {
    let mut b = world();
    let mut ctx = b.ctx();
    for step in [builder_step, tend_step] {
        site(&mut ctx, 2, HOUSE_TILE, 4);
        let u = unit_in(&mut ctx, BUILDER, 0xf);
        u.set_order_target(&mut ctx, HOUSE);
        on_the_way(&mut ctx, u, HOUSE_TILE);
        step(&mut ctx, SLOT);
        assert!(stepped(&ctx, u) && u.phase(&ctx) == 0);
        // Next to it, but still between two tiles.
        site(&mut ctx, 2, DOOR_TILE, 4);
        for (x, y) in [(1, 0), (0, 1)] {
            on_the_way(&mut ctx, u, HERE);
            u.set_offset_x(&mut ctx, x);
            u.set_offset_y(&mut ctx, y);
            step(&mut ctx, SLOT);
            assert!(stepped(&ctx, u) && u.phase(&ctx) == 0);
        }
        u.set_offset_y(&mut ctx, 0);
        step(&mut ctx, SLOT);
        assert_eq!((u.phase(&ctx), u.counter(&ctx), u.facing_want(&ctx)), (1, 0x32, 0xb));
    }
}

/// A builder at work on [`HOUSE`], facing it, about to strike (frame 2, the counter at 1).
fn working(ctx: &mut Ctx, kind: u8) -> Unit {
    let u = unit_in(ctx, kind, 0xf);
    u.set_order_target(ctx, HOUSE);
    u.set_phase(ctx, 1);
    u.set_facing_want(ctx, 0xb);
    u.set_facing(ctx, 0xb);
    u.set_turn_delay(ctx, 1);
    u.set_frame_delay(ctx, 100);
    u.set_frames(ctx, 4);
    u.set_frame(ctx, 2);
    u.set_counter(ctx, 1);
    u.set_work_tile(ctx, HERE);
    u.set_site_kind(ctx, 2);
    u
}

#[test]
fn a_blow_of_the_hammer_takes_the_building_two_points_further() {
    let mut b = world();
    let mut ctx = b.ctx();
    for step in [builder_step, tend_step] {
        for (even, code) in [(true, 0xf), (false, 0x10)] {
            let h = site(&mut ctx, 2, DOOR_TILE, 4);
            let u = working(&mut ctx, BUILDER);
            // The repair draws before each frame too.
            u.set_frame(&mut ctx, 1);
            u.set_frame_ticks(&mut ctx, 99);
            next_random(&mut ctx, |r| (r & 1 == 0) == even);
            step(&mut ctx, SLOT);
            assert_eq!((u.frame(&ctx), u.counter(&ctx), h.progress(&ctx)), (2, 0x14, 6));
            assert_eq!(effects(&mut ctx), [(code, DOOR_TILE)]);
            assert_eq!(sound_of(&ctx, u), Some((0x2500, LOUDNESS)));
        }
        // Damage is mended first, finished or not.
        for done in [4, 10] {
            let h = site(&mut ctx, 2, DOOR_TILE, done);
            h.set_alternate_progress(&mut ctx, 5);
            working(&mut ctx, BUILDER);
            step(&mut ctx, SLOT);
            assert_eq!((h.alternate_progress(&ctx), h.progress(&ctx)), (3, done));
            effects(&mut ctx);
        }
    }
}

#[test]
fn a_builder_strikes_only_in_time() {
    let mut b = world();
    let mut ctx = b.ctx();
    // (counter, frame, counter after): the counter waits at 0 for the frame.
    for (counter, frame, after) in [(5, 2, 4), (1, 1, 0), (0, 3, 0)] {
        for step in [builder_step, tend_step] {
            let h = site(&mut ctx, 2, DOOR_TILE, 4);
            let u = working(&mut ctx, BUILDER);
            u.set_counter(&mut ctx, counter);
            u.set_frame(&mut ctx, frame);
            step(&mut ctx, SLOT);
            assert_eq!((u.counter(&ctx), h.progress(&ctx), effects(&mut ctx)), (after, 4, vec![]));
        }
    }
    // It turns to its work first.
    for step in [builder_step, tend_step] {
        let h = site(&mut ctx, 2, DOOR_TILE, 4);
        let u = working(&mut ctx, BUILDER);
        u.set_facing(&mut ctx, 0xd);
        step(&mut ctx, SLOT);
        assert_eq!((u.facing(&ctx), u.counter(&ctx), u.frame_ticks(&ctx), h.progress(&ctx)), (0xc, 1, 0, 4));
    }
}

#[test]
fn only_the_player_hears_his_builders() {
    let mut b = world();
    let mut ctx = b.ctx();
    for step in [builder_step, tend_step] {
        for done in [4, 10] {
            site(&mut ctx, 2, DOOR_TILE, done);
            let u = working(&mut ctx, BUILDER);
            u.set_owner(&mut ctx, OTHER);
            step(&mut ctx, SLOT);
            assert_eq!(sound_of(&ctx, u), None, "{done} of 10 done");
            effects(&mut ctx);
        }
    }
}

#[test]
fn a_finished_building_frees_the_builder() {
    let mut b = world();
    let mut ctx = b.ctx();
    // The order to found and the order to repair say so with another sound.
    for (step, sound) in [(builder_step as fn(&mut Ctx, u16), 0x1200), (tend_step, 0x1500)] {
        site(&mut ctx, 2, DOOR_TILE, 10);
        let u = working(&mut ctx, BUILDER);
        u.set_next_tile(&mut ctx, 0x1011);
        u.set_goal(&mut ctx, FAR);
        // Only a wall has a next piece.
        set_waypoints(&mut ctx, u, &[0x1015]);
        step(&mut ctx, SLOT);
        assert!(stopped(&ctx, u));
        assert_eq!((u.goal(&ctx), u.site_kind(&ctx), u.work_tile(&ctx)), (0x1011, 0xff, NONE));
        assert_eq!((sound_of(&ctx, u), effects(&mut ctx)), (Some((sound, LOUDNESS)), vec![]));
    }
    // The first one leaves a sound that is still playing.
    for (step, sound) in [(builder_step as fn(&mut Ctx, u16), (0x2500, 1)), (tend_step, (0x1500, LOUDNESS))] {
        let u = working(&mut ctx, BUILDER);
        play(&mut ctx, u, 0x2500);
        step(&mut ctx, SLOT);
        assert_eq!((u.order_state(&ctx), sound_of(&ctx, u)), (0, Some(sound)));
    }
}

#[test]
fn a_finished_piece_of_wall_leads_to_the_next() {
    let mut b = world();
    let mut ctx = b.ctx();
    site(&mut ctx, 2, DOOR_TILE, 10);
    for (queue, goes_on) in [(vec![0x1012, 0x1013], true), (vec![], false)] {
        let u = working(&mut ctx, BUILDER);
        u.set_site_kind(&mut ctx, WALL);
        set_waypoints(&mut ctx, u, &queue);
        builder_step(&mut ctx, SLOT);
        if goes_on {
            assert!(heads_for(&ctx, u, 0x1012));
            assert_eq!((u.state(&ctx), u.phase(&ctx), u.work_tile(&ctx)), (0xb, 0, 0x1012));
            assert_eq!((u.site_kind(&ctx), waypoints(&ctx, u)), (WALL, vec![0x1013]));
            assert_eq!(sound_of(&ctx, u), None);
        } else {
            assert!(stopped(&ctx, u));
        }
    }
}

// The healer.

/// A patient at `tile` with `health` of 20.
fn patient(ctx: &mut Ctx, tile: u16, health: u16) -> Unit {
    UnitStats::at(SOLDIER as u32).set_max_health(ctx, 20);
    let p = put(ctx, MATE, HUMAN, SOLDIER, tile);
    p.set_health(ctx, health);
    p
}

fn healer(ctx: &mut Ctx, phase: u8) -> Unit {
    let u = working(ctx, HEALER);
    u.set_order_target(ctx, MATE);
    u.set_phase(ctx, phase);
    u
}

#[test]
fn a_healer_walks_after_its_patient() {
    let mut b = world();
    let mut ctx = b.ctx();
    patient(&mut ctx, 0x1015, 5);
    let u = healer(&mut ctx, 0);
    tend_step(&mut ctx, SLOT);
    assert!(heads_for(&ctx, u, 0x1015));
    assert_eq!((u.phase(&ctx), u.next_tile(&ctx)), (0, 0x1011), "and it set off");
    // The patient stayed where it was.
    let u = healer(&mut ctx, 0);
    on_the_way(&mut ctx, u, 0x1015);
    tend_step(&mut ctx, SLOT);
    assert!(stepped(&ctx, u) && SELECTED_UNIT.get(&ctx) == SLOT);
    // Only in state 0xf.
    let u = healer(&mut ctx, 0);
    u.set_state(&mut ctx, 0xb);
    tend_step(&mut ctx, SLOT);
    assert_eq!((u.goal(&ctx), u.phase(&ctx)), (HERE, 0));
}

#[test]
fn a_healer_next_to_its_patient_starts() {
    let mut b = world();
    let mut ctx = b.ctx();
    let p = patient(&mut ctx, 0x1011, 5);
    // It faces the tile the patient moves to.
    p.set_next_tile(&mut ctx, 0x1110);
    let u = healer(&mut ctx, 0);
    u.set_offset_x(&mut ctx, 1);
    u.set_goal(&mut ctx, 0x1011);
    u.set_order_state(&mut ctx, 6);
    tend_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.counter(&ctx)), (0, 2), "between two tiles");
    u.set_offset_x(&mut ctx, 0);
    tend_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.counter(&ctx), u.facing_want(&ctx)), (1, 0x32, 0xd));
}

#[test]
fn a_healer_gives_two_points_at_a_time_up_to_half_the_full_health() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (health, after, state) in [(5, 7, 0xf), (9, 11, 0xf), (10, 10, 7), (15, 15, 7)] {
        let p = patient(&mut ctx, 0x1111, health);
        let u = healer(&mut ctx, 1);
        u.set_goal(&mut ctx, 0x1111);
        tend_step(&mut ctx, SLOT);
        assert_eq!((p.health(&ctx), u.state(&ctx)), (after, state), "from {health} of 20");
        let healed = state == 0xf;
        assert_eq!(effects(&mut ctx).len(), healed as usize);
        assert_eq!(sound_of(&ctx, u), Some((if healed { 0x2500 } else { 0x1500 }, LOUDNESS)));
    }
}

#[test]
fn a_healer_goes_after_a_patient_that_walks_off() {
    let mut b = world();
    let mut ctx = b.ctx();
    let p = patient(&mut ctx, 0x1015, 5);
    let u = healer(&mut ctx, 1);
    u.set_goal(&mut ctx, 0x1111);
    tend_step(&mut ctx, SLOT);
    assert!(heads_for(&ctx, u, 0x1015));
    assert_eq!((u.phase(&ctx), u.state(&ctx), p.health(&ctx), u.counter(&ctx)), (0, 0xf, 5, 1));
}

#[test]
fn the_working_frame_holds_for_five_draws_on_average() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (frame, lucky, after) in [(2, true, 3), (2, false, 2), (1, false, 2)] {
        patient(&mut ctx, 0x1111, 5);
        let u = healer(&mut ctx, 1);
        u.set_goal(&mut ctx, 0x1111);
        u.set_counter(&mut ctx, 9);
        u.set_frame(&mut ctx, frame);
        u.set_frame_delay(&mut ctx, 1);
        next_random(&mut ctx, |r| r.is_multiple_of(5) == lucky);
        tend_step(&mut ctx, SLOT);
        assert_eq!(u.frame(&ctx), after, "from frame {frame}, lucky {lucky}");
    }
}

#[test]
fn other_types_have_nothing_to_tend() {
    let mut b = world();
    let mut ctx = b.ctx();
    let u = working(&mut ctx, SOLDIER);
    u.set_phase(&mut ctx, 0);
    tend_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.state(&ctx)), (1, 0xf));
    let u = working(&mut ctx, SOLDIER);
    tend_step(&mut ctx, SLOT);
    assert!(stopped(&ctx, u));
    let u = working(&mut ctx, HEALER);
    u.set_phase(&mut ctx, 2);
    tend_step(&mut ctx, SLOT);
    assert_eq!((u.phase(&ctx), u.state(&ctx), u.counter(&ctx)), (2, 0xf, 1));
}

// A building as the target.

/// A unit in state 0xd that wants into [`HOUSE`], a building with room for two at `tile`.
fn visitor(ctx: &mut Ctx, kind: u8, house: u8, clan: u8, tile: u16) -> (Unit, Building) {
    let h = build(ctx, HOUSE, clan, house, tile);
    crate::groups::reset(ctx, h.members().addr, 2);
    h.set_target2(ctx, NONE);
    h.set_training_active(ctx, 0);
    h.set_level(ctx, 0);
    h.set_level_rising(ctx, 0);
    let u = unit_in(ctx, kind, 0xd);
    u.set_order_target(ctx, HOUSE);
    u.set_list_flag(ctx, 1);
    (u, h)
}

/// The units in the building.
fn inside(ctx: &mut Ctx, h: Building) -> Vec<u16> {
    let list = h.members().addr;
    let n = crate::groups::len_reg(ctx, list) as u16;
    (0..n).map(|i| crate::groups::value_at(ctx, list, i) as u16).collect()
}

fn go_in(ctx: &mut Ctx) {
    building_target_step(ctx, SLOT as u32);
}

#[test]
fn a_visitor_walks_to_its_building() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, _) = visitor(&mut ctx, SOLDIER, 2, HUMAN, HOUSE_TILE);
    on_the_way(&mut ctx, u, FAR);
    go_in(&mut ctx);
    assert!(stepped(&ctx, u) && u.goal(&ctx) == FAR);
    // Without a goal it takes the building.
    let (u, _) = visitor(&mut ctx, SOLDIER, 2, HUMAN, HOUSE_TILE);
    go_in(&mut ctx);
    assert!(heads_for(&ctx, u, HOUSE_TILE));
    assert_eq!(u.next_tile(&ctx), 0x1111);
    super::footprint::vacate(&mut ctx, SLOT as u32, 0x1111, 0, 0, 0, 0, 0);
    // Next to it, between two tiles.
    let (u, h) = visitor(&mut ctx, SOLDIER, 2, HUMAN, DOOR_TILE);
    on_the_way(&mut ctx, u, FAR);
    u.set_offset_x(&mut ctx, 1);
    go_in(&mut ctx);
    assert!(stepped(&ctx, u) && inside(&mut ctx, h).is_empty());
    // Every type stays put without a building, but the flyer (see below).
    for kind in [SOLDIER, ENVOY, 0x19, TRUCK] {
        let (u, _) = visitor(&mut ctx, kind, 2, HUMAN, DOOR_TILE);
        u.set_order_target(&mut ctx, NONE);
        on_the_way(&mut ctx, u, FAR);
        go_in(&mut ctx);
        assert_eq!((u.counter(&ctx), u.state(&ctx)), (0, 0xd), "type {kind:#x}");
    }
}

#[test]
fn a_visitor_moves_in_and_becomes_a_resident() {
    // (type, building type, type inside)
    for (kind, house, after) in [
        (SOLDIER, 2, RESIDENT),
        (0x19, 3, RESIDENT),
        (RESIDENT, 2, RESIDENT),
        (ENVOY, 2, RESIDENT),
        (SOLDIER, 0x13, SOLDIER),
        (SOLDIER, 0x15, SOLDIER),
        (RESIDENT, 0x15, RESIDENT),
    ] {
        let mut b = world();
        let mut ctx = b.ctx();
        EXTENT_ADJUST.set(&mut ctx, 2);
        let (u, h) = visitor(&mut ctx, kind, house, HUMAN, DOOR_TILE);
        // Not at full health (of 0), or the type 0x13 has nothing to do for it.
        u.set_health(&mut ctx, 1);
        u.set_range(&mut ctx, 9);
        go_in(&mut ctx);
        assert!(gone_in(&ctx, u, 0xe, DOOR_TILE), "type {kind:#x} into {house:#x}");
        assert_eq!((u.kind(&ctx), inside(&mut ctx, h)), (after, vec![SLOT]));
        let made = after != kind;
        assert_eq!(u.range(&ctx), if made { 5 } else { 9 }, "a new resident gets the values of its type");
    }
}

#[test]
fn a_visitor_that_is_refused_stops() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, h) = visitor(&mut ctx, SOLDIER, 2, HUMAN, DOOR_TILE);
    crate::groups::reset(&mut ctx, h.members().addr, 0);
    go_in(&mut ctx);
    assert!(stopped(&ctx, u));
    assert_eq!((u.kind(&ctx), occupant(&ctx, HERE), inside(&mut ctx, h)), (SOLDIER, Some(SLOT), vec![]));
}

#[test]
fn a_building_of_type_8_of_the_clan_has_a_door_to_go_to() {
    let mut b = world();
    let mut ctx = b.ctx();
    for (kind, door) in [(SOLDIER, 0x303), (3, 0x403), (ENVOY, 0x303)] {
        // Even next to it.
        let (u, h) = visitor(&mut ctx, kind, 8, HUMAN, DOOR_TILE);
        go_in(&mut ctx);
        assert!(heads_for(&ctx, u, DOOR_TILE + door), "type {kind:#x}");
        assert_eq!((u.work_tile(&ctx), u.state(&ctx), u.on_map(&ctx)), (DOOR_TILE + door, 0x15, 1));
        assert_eq!(inside(&mut ctx, h), []);
    }
    // One of another clan is a building like any other.
    let (u, _) = visitor(&mut ctx, SOLDIER, 8, OTHER, HOUSE_TILE);
    go_in(&mut ctx);
    assert!(heads_for(&ctx, u, HOUSE_TILE));
    assert_eq!((u.state(&ctx), u.work_tile(&ctx)), (0xd, NONE));
}

/// Puts the unit in an AI squad without a zone.
fn in_squad(ctx: &mut Ctx, u: Unit) -> Squad {
    u.set_owner(ctx, AI);
    u.set_squad(ctx, 0);
    u.set_squad_next(ctx, NONE);
    let sq = Squad::at(0);
    sq.set_first_unit(ctx, SLOT);
    sq.set_units(ctx, 1);
    ctx.wr32(sq.addr + 0xc, u32::MAX);
    sq
}

#[test]
fn an_envoy_is_used_up_by_its_errand() {
    let mut b = world();
    let mut ctx = b.ctx();
    // At a trading post of its own clan.
    let (u, _) = visitor(&mut ctx, ENVOY, 0x10, AI, DOOR_TILE);
    let sq = in_squad(&mut ctx, u);
    go_in(&mut ctx);
    assert!(gone_in(&ctx, u, 0, DOOR_TILE));
    assert_eq!((u.kind(&ctx), SELECTED_UNIT.get(&ctx), sq.units(&ctx)), (ENVOY, NONE, 0));
    // At the sanctuary of another clan it ends the alliance with it.
    for clan in [HUMAN, OTHER] {
        let other = [OTHER, HUMAN][(clan == OTHER) as usize];
        for (a, b) in [(clan, other), (other, clan)] {
            player(&ctx, a as u32).set_ally_mask(&mut ctx, 1 << b);
        }
        let (u, h) = visitor(&mut ctx, ENVOY, 2, other, DOOR_TILE);
        u.set_owner(&mut ctx, clan);
        go_in(&mut ctx);
        assert!(gone_in(&ctx, u, 0, DOOR_TILE), "clan {clan}");
        assert_eq!((u.kind(&ctx), inside(&mut ctx, h)), (ENVOY, vec![]));
        assert_eq!([HUMAN, OTHER].map(|c| player(&ctx, c as u32).ally_mask(&ctx)), [0, 0]);
    }
    // The squad of the computer's envoy loses it there too.
    let (u, _) = visitor(&mut ctx, ENVOY, 2, OTHER, DOOR_TILE);
    let sq = in_squad(&mut ctx, u);
    go_in(&mut ctx);
    assert!(gone_in(&ctx, u, 0, DOOR_TILE));
    assert_eq!(sq.units(&ctx), 0);
}

// The flyer at its pad.

/// Where a flyer lands at a building.
const PAD: u16 = HOUSE_TILE + 1;

/// A flyer above the pad of its building, facing it, with `mode` as its height.
fn landing(ctx: &mut Ctx, clan: u8, mode: u8) -> (Unit, Building) {
    let (u, h) = visitor(ctx, FLYER, 0x12, clan, HOUSE_TILE);
    for t in [PAD, HERE] {
        crate::map::tiles::tile_flags_clear(ctx, t as u32, 3);
    }
    u.set_tile(ctx, PAD);
    u.set_next_tile(ctx, PAD);
    u.set_goal(ctx, PAD);
    u.set_facing(ctx, 5);
    u.set_mode(ctx, mode);
    UnitStats::at(FLYER as u32).set_max_health(ctx, 40);
    TICK_COUNTER.set(ctx, 2);
    (u, h)
}

#[test]
fn a_flyer_goes_to_the_pad_of_its_building() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, _) = visitor(&mut ctx, FLYER, 0x12, HUMAN, HOUSE_TILE);
    on_the_way(&mut ctx, u, FAR);
    go_in(&mut ctx);
    assert!(stepped(&ctx, u));
    for (flag, goes) in [(2, false), (1, true)] {
        let (u, _) = visitor(&mut ctx, FLYER, 0x12, HUMAN, HOUSE_TILE);
        crate::map::tiles::tile_flags_clear(&mut ctx, PAD as u32, 3);
        crate::map::tiles::tile_flags_set(&mut ctx, PAD, flag);
        go_in(&mut ctx);
        // Only another one in the air keeps it off.
        assert_eq!(heads_for(&ctx, u, PAD), goes, "flag {flag}");
        assert_eq!(u.goal(&ctx), if goes { PAD } else { HERE });
        assert_eq!((u.next_tile(&ctx), u.list_flag(&ctx)), (HERE, 1));
    }
}

#[test]
fn a_flyer_turns_and_comes_down_every_other_tick() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, h) = landing(&mut ctx, HUMAN, 3);
    u.set_facing(&mut ctx, 6);
    u.set_turn_delay(&mut ctx, 2);
    go_in(&mut ctx);
    assert_eq!((u.facing_want(&ctx), u.facing(&ctx), u.mode(&ctx), u.list_flag(&ctx)), (5, 6, 3, 1));
    let mut seen = vec![];
    for tick in 3..=6 {
        TICK_COUNTER.set(&mut ctx, tick);
        go_in(&mut ctx);
        seen.push((u.mode(&ctx), h.training_active(&ctx)));
    }
    // It lands in height 1 and its building starts on it.
    assert_eq!(seen, [(3, 0), (2, 0), (2, 0), (1, 1)]);
    assert_eq!((h.target2(&ctx), h.tag(&ctx), u.list_flag(&ctx), u.on_map(&ctx)), (SLOT, FLYER, 0, 1));
    TICK_COUNTER.set(&mut ctx, 8);
    h.set_target2(&mut ctx, NONE);
    go_in(&mut ctx);
    assert_eq!((u.mode(&ctx), h.target2(&ctx)), (1, NONE), "no lower, and no second start");
}

#[test]
fn a_flyer_with_nothing_to_do_there_rises_and_goes_idle() {
    let mut b = world();
    let mut ctx = b.ctx();
    // (its armament, its health of 40, the clan of the building, no building at all)
    for (what, arms, health, clan, none, waits) in [
        ("nothing to load or mend", 5, 40, HUMAN, false, true),
        ("damaged", 5, 39, HUMAN, false, false),
        ("out of arms", 4, 40, HUMAN, false, false),
        ("lost building", 4, 39, OTHER, false, true),
        ("no building", 4, 39, HUMAN, true, true),
    ] {
        for (tick, up) in [(2, 1), (3, 0)] {
            let (u, _) = landing(&mut ctx, clan, 0x20);
            u.set_byte_da(&mut ctx, arms);
            u.set_health(&mut ctx, health);
            if none {
                u.set_order_target(&mut ctx, NONE);
            }
            TICK_COUNTER.set(&mut ctx, tick);
            go_in(&mut ctx);
            let mode = if waits { 0x20 + up } else { 0x20 - up };
            assert_eq!((u.mode(&ctx), u.state(&ctx), u.list_flag(&ctx)), (mode, 0xd, 0), "{what}, tick {tick}");
        }
    }
    let (u, _) = landing(&mut ctx, OTHER, 0x32);
    go_in(&mut ctx);
    assert!(stopped(&ctx, u));
    assert_eq!(u.mode(&ctx), 0x32);
}

// The other types.

/// A vehicle at the door of its building, facing it.
fn at_the_door(ctx: &mut Ctx) -> (Unit, Building) {
    let (u, h) = visitor(ctx, TRUCK, 0xe, HUMAN, HOUSE_TILE);
    u.set_work_tile(ctx, HERE);
    u.set_facing(ctx, 5);
    u.set_health(ctx, 7);
    h.set_level(ctx, 7);
    (u, h)
}

#[test]
fn a_vehicle_drives_to_the_door() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, _) = at_the_door(&mut ctx);
    on_the_way(&mut ctx, u, FAR);
    go_in(&mut ctx);
    assert!(stepped(&ctx, u));
    for (blocked, goes) in [(true, false), (false, true)] {
        let (u, h) = at_the_door(&mut ctx);
        u.set_work_tile(&mut ctx, 0x1015);
        if blocked {
            block(&mut ctx, 0x1015);
        } else {
            crate::map::tiles::tile_flags_clear(&mut ctx, 0x1015, 1);
        }
        go_in(&mut ctx);
        assert_eq!(heads_for(&ctx, u, 0x1015), goes);
        assert_eq!((u.facing_want(&ctx), h.level_rising(&ctx)), (0, 0));
    }
}

#[test]
fn a_vehicle_drives_in_through_the_open_door() {
    let mut b = world();
    let mut ctx = b.ctx();
    let (u, h) = at_the_door(&mut ctx);
    u.set_facing(&mut ctx, 6);
    u.set_turn_delay(&mut ctx, 2);
    go_in(&mut ctx);
    assert_eq!((u.facing_want(&ctx), u.facing(&ctx), h.level_rising(&ctx)), (5, 6, 0));
    h.set_level(&mut ctx, 6);
    go_in(&mut ctx);
    assert_eq!((u.facing(&ctx), h.level_rising(&ctx), u.state(&ctx)), (5, 1, 0xd), "the door opens");
    assert_eq!(h.training_active(&ctx), 0);
    h.set_level(&mut ctx, 7);
    // Busy or not.
    h.set_training_active(&mut ctx, 1);
    go_in(&mut ctx);
    assert!(gone_in(&ctx, u, 0xe, HOUSE_TILE));
    assert_eq!((h.target2(&ctx), h.tag(&ctx), h.training_progress(&ctx)), (SLOT, TRUCK, 700));
}
