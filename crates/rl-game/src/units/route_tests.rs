use super::*;
use crate::layout::players::player;
use crate::layout::units::{UNIT_BLOCKS_PTR, Unit, unit};
use crate::port::testing::FlatBackend;
use crate::units::footprint::occupy;
use crate::units::request::{ROUTE_TARGET, request_route};
use crate::units::test_world::*;

const SLOT: u16 = 1;
const HERE: u16 = 0x1010;
/// Four tiles to the right of [`HERE`].
const THERE: u16 = 0x1014;
const SOLDIER: u8 = 0;
/// A type that takes two by two tiles.
const TRUCK: u8 = 0xb;
/// The occupant words of the open ground and of the rocks: the numbers of their regions, as
/// `map::regions::number_regions` gives them.
const GROUND: u16 = 1;
const ROCK: u16 = 2;

/// Open ground, with everything outside the map blocked.
fn terrain() -> FlatBackend {
    let mut b = world();
    let mut ctx = b.ctx();
    let flags = crate::layout::map::TILE_FLAGS_PTR.get(&ctx);
    for t in 0..0x1_0000u32 {
        if t & 0xff < 64 && t >> 8 < 64 { set_occupant(&mut ctx, t, GROUND) } else { ctx.wr8(flags + t, 1) }
    }
    b
}

fn set_occupant(ctx: &mut Ctx, tile: u32, word: u16) {
    ctx.wr16(TILE_OCCUPANT_PTR.get(ctx) + tile * 2, word);
}

fn rock(ctx: &mut Ctx, tile: u16) {
    block(ctx, tile);
    set_occupant(ctx, tile as u32, ROCK);
}

/// Rocks in column 0x11, next to [`HERE`], in the given rows.
fn rock_wall(ctx: &mut Ctx, rows: std::ops::RangeInclusive<u16>) {
    for y in rows {
        rock(ctx, y << 8 | 0x11);
    }
}

fn buffer(ctx: &Ctx) -> u32 {
    ctx.rd32(UNIT_BLOCKS_PTR.get(ctx) + SLOT as u32 * 4)
}

/// A unit at `from`, on the map, that asks for a route to `to`.
fn ask(ctx: &mut Ctx, kind: u8, from: u16, to: u16, no_unit: u8, no_building: u8) -> Unit {
    set_occupant(ctx, from as u32, GROUND);
    let u = put(ctx, SLOT, HUMAN, kind, from);
    occupy(ctx, SLOT as u32, from as u32, 0, 0, 0, 0, 0);
    let buf = buffer(ctx);
    assert_eq!(request_route(ctx, from as u32, to, SLOT, 1, buf, no_unit, no_building) & 0xff, 1);
    assert_eq!((ROUTE_DONE.get(ctx), ROUTE_TARGET.get(ctx)), (0, 0xffff), "a request for the tile itself");
    u
}

/// The result code and the route found (first step first), checking the flags that go with it.
fn planned(ctx: &mut Ctx) -> (u8, Vec<u16>) {
    plan_route(ctx);
    let mut p = path(ctx, SLOT);
    p.reverse();
    let code = ROUTE_RESULT.get(ctx);
    assert_eq!((ROUTE_DONE.get(ctx), SELECTION_FLAG_B.get(ctx)), (1, !matches!(code, 6 | 8) as u8));
    (code, p)
}

fn route(ctx: &mut Ctx, kind: u8, from: u16, to: u16) -> (u8, Vec<u16>) {
    ask(ctx, kind, from, to, 0, 0);
    planned(ctx)
}

#[test]
fn nothing_is_planned_without_a_pending_request() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    rock_wall(&mut ctx, 0x0e..=0x13);
    ask(&mut ctx, SOLDIER, HERE, THERE, 0, 0);
    for (a, b, done) in [(0, 0, 0), (1, 1, 0), (1, 0, 1)] {
        SELECTION_FLAG_A.set(&mut ctx, a);
        SELECTION_FLAG_B.set(&mut ctx, b);
        ROUTE_DONE.set(&mut ctx, done);
        plan_route(&mut ctx);
        assert_eq!((SELECTION_FLAG_B.get(&ctx), ROUTE_DONE.get(&ctx)), (b, done));
        assert_eq!(path(&ctx, SLOT), []);
    }
}

#[test]
fn the_route_goes_round_the_nearer_end_of_a_wall() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    // Three rows up against four down.
    rock_wall(&mut ctx, 0x0e..=0x13);
    assert_eq!(route(&mut ctx, SOLDIER, HERE, THERE), (1, vec![0x0f10, 0x0e10, 0x0d11, 0x0e12]));
    let mut b = terrain();
    let mut ctx = b.ctx();
    rock_wall(&mut ctx, 0x0d..=0x12);
    assert_eq!(route(&mut ctx, SOLDIER, HERE, THERE), (1, vec![0x1110, 0x1210, 0x1311, 0x1212]));
}

#[test]
fn between_ways_of_the_same_length_a_draw_decides() {
    for (lucky, way) in [(true, [0x0f10, 0x0e10, 0x0d11, 0x0e12]), (false, [0x1110, 0x1210, 0x1311, 0x1212])] {
        let mut b = terrain();
        let mut ctx = b.ctx();
        rock_wall(&mut ctx, 0x0e..=0x12);
        next_random(&mut ctx, |r| (r & 3 == 0) == lucky);
        assert_eq!(route(&mut ctx, SOLDIER, HERE, THERE), (1, way.to_vec()));
    }
}

#[test]
fn a_large_unit_keeps_its_left_and_upper_tiles_clear_of_the_wall() {
    // Its tile is the lower right one: above the wall it passes one row lower than below it.
    let mut b = terrain();
    let mut ctx = b.ctx();
    rock_wall(&mut ctx, 0x0e..=0x13);
    assert_eq!(route(&mut ctx, TRUCK, HERE, 0x1016), (1, vec![0x0f10, 0x0e10, 0x0d11, 0x0d12, 0x0e13]));
    let mut b = terrain();
    let mut ctx = b.ctx();
    rock_wall(&mut ctx, 0x0b..=0x11);
    assert_eq!(route(&mut ctx, TRUCK, HERE, 0x1016), (1, vec![0x1110, 0x1210, 0x1311, 0x1312, 0x1213]));
}

#[test]
fn a_side_that_ends_at_the_edge_of_the_map_is_dropped() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    rock_wall(&mut ctx, 0..=0x12);
    assert_eq!(route(&mut ctx, SOLDIER, HERE, THERE), (1, vec![0x1110, 0x1210, 0x1311, 0x1212]));
    let mut b = terrain();
    let mut ctx = b.ctx();
    rock_wall(&mut ctx, 0x0e..=63);
    assert_eq!(route(&mut ctx, SOLDIER, HERE, THERE), (1, vec![0x0f10, 0x0e10, 0x0d11, 0x0e12]));
}

#[test]
fn a_wall_across_the_map_has_no_way_round() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    rock_wall(&mut ctx, 0..=63);
    assert_eq!(route(&mut ctx, SOLDIER, HERE, THERE), (6, vec![]));
}

#[test]
fn a_unit_with_every_neighbour_blocked_has_no_route() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    let ring: Vec<u16> = (0..16).map(|i| 0x0f0f + i % 4 + i / 4 * 0x100).collect();
    for &t in ring.iter().filter(|&&t| t != HERE) {
        rock(&mut ctx, t);
    }
    assert_eq!(route(&mut ctx, SOLDIER, HERE, THERE), (8, vec![]));
    // One free neighbour is enough to try.
    let mut b = terrain();
    let mut ctx = b.ctx();
    for &t in ring.iter().filter(|&&t| t != HERE && t != 0x0f0f) {
        rock(&mut ctx, t);
    }
    assert_ne!(route(&mut ctx, SOLDIER, HERE, THERE).0, 8);
    // At a corner only the three tiles on the map count.
    let mut b = terrain();
    let mut ctx = b.ctx();
    for t in [0x0001, 0x0100, 0x0101] {
        rock(&mut ctx, t);
    }
    assert_eq!(route(&mut ctx, SOLDIER, 0, THERE), (8, vec![]));
}

#[test]
fn a_large_unit_walled_in_has_no_route() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    // The unit covers columns and rows 0xf and 0x10; the ring around that is rock.
    let ring = |x: u16, y: u16| x == 0x0e || x == 0x11 || y == 0x0e || y == 0x11;
    for (x, y) in (0x0e..=0x11).flat_map(|y| (0x0e..=0x11).map(move |x| (x, y))).filter(|&(x, y)| ring(x, y)) {
        rock(&mut ctx, y << 8 | x);
    }
    assert_eq!(route(&mut ctx, TRUCK, HERE, 0x1016), (8, vec![]));
    // In the corner of the map its edges do for half of the ring.
    let mut b = terrain();
    let mut ctx = b.ctx();
    for t in [0x0002, 0x0102, 0x0202, 0x0201, 0x0200] {
        rock(&mut ctx, t);
    }
    assert_eq!(route(&mut ctx, TRUCK, 0x0101, 0x0107), (8, vec![]));
}

#[test]
fn both_sides_failing_at_once_is_no_route_at_all() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    // Nothing is blocked around the last tile of the map, so the search has no wall to follow and
    // turns from the direction of tile 0xffff, off the map.
    assert_eq!(route(&mut ctx, SOLDIER, 0x3f3f, THERE), (8, vec![]));
}

/// Surrounds the tile 0x1013 with units of `clan` in the slots from 10 on.
fn guard(ctx: &mut Ctx, clan: u8) {
    for (slot, (dx, dy)) in (10..).zip(DIRECTIONS) {
        let t = 0x1013 + dx + dy * 0x100;
        put(ctx, slot, clan, SOLDIER, t as u16);
        occupy(ctx, slot as u32, t as u32, 0, 0, 0, 0, 0);
    }
}

/// Surrounds the tile 0x1013 with a wall of `clan`, the buildings from 10 on.
fn wall_in(ctx: &mut Ctx, clan: u8) {
    wall_types(ctx);
    for (id, (dx, dy)) in (10..).zip(DIRECTIONS) {
        wall(ctx, id, clan, (0x1013 + dx + dy * 0x100) as u16);
    }
}

#[test]
fn a_target_out_of_reach_is_given_up_at_the_first_blocker() {
    // Both sides circle the target until their route is full. The original then cuts route B
    // short, but takes route A, whole.
    let circle = vec![0x0f11, 0x0e12, 0x0e13];
    for (no_unit, code) in [(0, 4), (1, 3)] {
        let mut b = terrain();
        let mut ctx = b.ctx();
        guard(&mut ctx, OTHER);
        ask(&mut ctx, SOLDIER, 0x1011, 0x1013, no_unit, 0);
        next_random(&mut ctx, |r| r & 3 == 0);
        let (got, way) = planned(&mut ctx);
        assert_eq!(got, code, "units skipped: {no_unit}");
        assert_eq!(way[..3], circle);
        // The unit it starts next to on side A: the one to the upper left.
        assert_eq!((ctx.rd16(TARGETS_A), ctx.rd8(TARGETS_A + 4)), (11, 1));
        assert_eq!((ctx.rd16(TARGETS_B), ctx.rd8(TARGETS_B + 4)), (10, 1));
    }
    for (no_building, code) in [(0, 5), (1, 3)] {
        let mut b = terrain();
        let mut ctx = b.ctx();
        wall_in(&mut ctx, OTHER);
        ask(&mut ctx, SOLDIER, 0x1011, 0x1013, 0, no_building);
        next_random(&mut ctx, |r| r & 3 == 0);
        let (got, way) = planned(&mut ctx);
        assert_eq!(got, code, "buildings skipped: {no_building}");
        assert_eq!(way[..3], circle);
        assert_eq!((ctx.rd16(TARGETS_A + 2), ctx.rd8(TARGETS_A + 5)), (11, 1));
    }
}

/// Sets up what the two traces leave for [`finish`]: a line of `tiles` to the right from
/// [`HERE`] for each side.
fn traced(ctx: &mut Ctx, tiles_a: u16, tiles_b: u16) {
    ask(ctx, SOLDIER, HERE, THERE, 0, 0);
    for (route, row, n) in [(ROUTE_A, 0x1000, tiles_a), (ROUTE_B, 0x2000, tiles_b)] {
        ctx.wr16(route, n);
        for i in 0..n {
            ctx.wr16(route + 2 + i as u32 * 2, row + i);
        }
    }
    memset(ctx, TARGETS_A, 0, 20);
}

/// The route [`finish`] hands over and its code.
fn finished(ctx: &mut Ctx, steps_a: u32, steps_b: u32) -> (u8, Vec<u16>) {
    finish(ctx, steps_a, steps_b);
    let mut p = path(ctx, SLOT);
    p.reverse();
    (ROUTE_RESULT.get(ctx), p)
}

#[test]
fn a_failed_side_a_leaves_the_blockers_of_side_b() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    for (found, steps, code) in [(4, 8, 4), (5, 9, 5)] {
        traced(&mut ctx, 4, 255);
        // Side A failed: its own blockers do not count.
        ctx.wr8(TARGETS_A + found, 1);
        ctx.wr8(TARGETS_A + steps, 2);
        ctx.wr8(TARGETS_B + found, 1);
        ctx.wr8(TARGETS_B + steps, 3);
        assert_eq!(finished(&mut ctx, 0xffff, 255), (code, vec![0x2000, 0x2001, 0x2002]), "up to the blocker");
    }
    // A unit comes before a building.
    traced(&mut ctx, 4, 255);
    for (at, v) in [(4, 1), (8, 2), (5, 1), (9, 3)] {
        ctx.wr8(TARGETS_B + at, v);
    }
    assert_eq!(finished(&mut ctx, 0xffff, 255), (4, vec![0x2000, 0x2001]));
}

#[test]
fn a_route_that_is_not_full_beats_the_blockers() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    traced(&mut ctx, 255, 3);
    ctx.wr8(TARGETS_A + 4, 1);
    assert_eq!(finished(&mut ctx, 255, 3), (1, vec![0x2000, 0x2001, 0x2002]));
    // The steps decide, not the tiles.
    traced(&mut ctx, 5, 3);
    assert_eq!(finished(&mut ctx, 2, 3), (1, vec![0x1000, 0x1001, 0x1002, 0x1003, 0x1004]));
}

// The lists of blockers.

/// An empty blocker list for the unit at [`HERE`], with the targets of side A in use.
fn listing(ctx: &mut Ctx) {
    ask(ctx, SOLDIER, HERE, THERE, 0, 0);
    OWN_OCCUPANT.set(ctx, GROUND);
    BLOCKER_COUNT.set(ctx, 0);
    TARGETS_PTR.set(ctx, TARGETS_A);
    memset(ctx, TARGETS_A, 0, 10);
    SIDE_STEPS.set(ctx, 7);
}

fn blockers(ctx: &Ctx) -> Vec<u16> {
    (0..BLOCKER_COUNT.get(ctx) as u32).map(|i| ctx.rd16(BLOCKERS + i * 2)).collect()
}

#[test]
fn blockers_are_listed_once_and_the_ground_never() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    rock(&mut ctx, 0x1111);
    for tile in [0x1212, 0x1111, 0x1111] {
        note_blocker(&mut ctx, tile);
    }
    assert_eq!(blockers(&ctx), [ROCK]);
    // The unit itself is no blocker, nor is a tile without a word.
    note_blocker(&mut ctx, HERE as u32);
    set_occupant(&mut ctx, 0x1212, 0);
    note_blocker(&mut ctx, 0x1212);
    assert_eq!(blockers(&ctx), [ROCK]);
}

#[test]
fn a_large_unit_is_listed_with_its_four_parts() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    put(&mut ctx, 5, OTHER, TRUCK, 0x2020);
    occupy(&mut ctx, 5, 0x2020, 0, 0, 0, 0, 0);
    put(&mut ctx, 6, OTHER, SOLDIER, 0x2030);
    occupy(&mut ctx, 6, 0x2030, 0, 0, 0, 0, 0);
    // Whatever part it meets first.
    note_blocker(&mut ctx, 0x1f1f);
    note_blocker(&mut ctx, 0x2030);
    let word = 0x4000 | 5 << 3 | 4;
    assert_eq!(blockers(&ctx), [word, word + 1, word + 2, word + 3, 0x4000 | 6 << 3]);
    note_blocker(&mut ctx, 0x2020);
    assert_eq!(BLOCKER_COUNT.get(&ctx), 5);
}

#[test]
fn a_building_is_listed_by_its_region() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    wall_types(&mut ctx);
    wall(&mut ctx, 3, OTHER, 0x2020);
    wall(&mut ctx, 4, OTHER, 0x2021);
    wall(&mut ctx, 5, OTHER, 0x2030);
    listing(&mut ctx);
    let region = |ctx: &Ctx, t: u32| ctx.rd8(FILL_MAP_PTR.get(ctx) + t) as u16;
    let (one, other) = (region(&ctx, 0x2020), region(&ctx, 0x2030));
    assert!(one != other && region(&ctx, 0x2021) == one);
    // Two pieces of one wall are one blocker, another wall is another.
    for t in [0x2020, 0x2021, 0x2030] {
        note_blocker(&mut ctx, t);
    }
    assert_eq!(blockers(&ctx), [0x8000 | one, 0x8000 | other]);
}

#[test]
fn a_full_blocker_list_takes_no_more() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    wall_types(&mut ctx);
    wall(&mut ctx, 3, OTHER, 0x2020);
    let (small, large) = (0x4000 | 6 << 3, 0x4000 | 5 << 3 | 4);
    for (word, n, after) in [
        (ROCK, 0xfe, 0xff),
        (ROCK, 0xff, 0xff),
        (small, 0xfe, 0xff),
        (small, 0xff, 0xff),
        (large, 0xfa, 0xfe),
        (large, 0xfb, 0xfb),
        (0x8000 | 3 << 5, 0xfe, 0xff),
        (0x8000 | 3 << 5, 0xff, 0xff),
    ] {
        BLOCKER_COUNT.set(&mut ctx, n);
        add_blocker(&mut ctx, 0x2020, word);
        assert_eq!(BLOCKER_COUNT.get(&ctx), after, "{word:#x} after {n:#x} entries");
    }
}

/// The unit kept as fallback target: slot, hostile, steps.
fn unit_kept(ctx: &Ctx) -> (u16, u8, u8) {
    assert_eq!(ctx.rd8(TARGETS_A + 4), 1);
    (ctx.rd16(TARGETS_A), ctx.rd8(TARGETS_A + 6), ctx.rd8(TARGETS_A + 8))
}

#[test]
fn the_first_unit_is_kept_until_a_hostile_one_comes() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    for (slot, clan) in [(5, HUMAN), (6, HUMAN), (7, OTHER), (8, OTHER), (9, AI)] {
        put(&mut ctx, slot, clan, SOLDIER, 0x2000 + slot);
    }
    let mut kept = vec![];
    for (steps, slot) in (1..).zip([5, 6, 7, 8]) {
        SIDE_STEPS.set(&mut ctx, steps);
        note_unit(&mut ctx, slot);
        kept.push(unit_kept(&ctx));
    }
    assert_eq!(kept, [(5, 0, 1), (5, 0, 1), (7, 1, 3), (7, 1, 3)]);
    // An ally is not hostile (its own view of the clan counts).
    listing(&mut ctx);
    player(&ctx, AI as u32).set_ally_mask(&mut ctx, 1 << HUMAN);
    note_unit(&mut ctx, 9);
    assert_eq!(unit_kept(&ctx), (9, 0, 7));
}

#[test]
fn only_walls_are_kept_as_building_targets() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    for (id, clan, kind) in [(3, OTHER, 2), (4, HUMAN, WALL), (5, HUMAN, WALL), (6, OTHER, WALL), (7, OTHER, WALL)] {
        let b = Building::at(id);
        b.set_owner(&mut ctx, clan);
        b.set_kind(&mut ctx, kind);
    }
    let mut kept = vec![];
    for (steps, id) in (1..).zip([3, 4, 5, 6, 7]) {
        SIDE_STEPS.set(&mut ctx, steps);
        note_building(&mut ctx, id);
        let t = TARGETS_A;
        kept.push((ctx.rd8(t + 5), ctx.rd16(t + 2), ctx.rd8(t + 7), ctx.rd8(t + 9)));
    }
    assert_eq!(kept, [(0, 0, 0, 0), (1, 4, 0, 2), (1, 4, 0, 2), (1, 6, 1, 4), (1, 6, 1, 4)]);
}

// The steps of the search.

#[test]
fn a_turn_takes_the_first_free_tile_on_its_side() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    rock_wall(&mut ctx, 0x0f..=0x11);
    // Facing right at the wall: up and round to the left on side 0, down on side 1.
    assert_eq!(turn(&mut ctx, HERE as u32, 0x1011, 0), (0x0f10, 0x0f11));
    assert_eq!(turn(&mut ctx, HERE as u32, 0x1011, 1), (0x1110, 0x1111));
    assert_eq!(turn(&mut ctx, HERE as u32, 0x100f, 0), (0x100f, 0x100f), "free at once");
    // Walled in it comes back to where it started.
    for t in [0x0f10, 0x0f0f, 0x100f, 0x110f, 0x1110] {
        rock(&mut ctx, t);
    }
    assert_eq!(turn(&mut ctx, HERE as u32, 0x1011, 0), (0xffff, 0x1111));
    assert_eq!(turn(&mut ctx, HERE as u32, 0x1011, 1), (0xffff, 0x0f11));
    // A wall further off is never met again: ten turns, a full round of eight and two more (the
    // last of them is not taken into account).
    assert_eq!(turn(&mut ctx, HERE as u32, 0x1014, 1), (0xffff, 0x1111));
}

#[test]
fn the_wall_of_a_large_unit_is_the_blocked_tile_it_does_not_cover_next() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    PATH_FOOTPRINT.set(&mut ctx, 1);
    assert_eq!(wall_occupant(&mut ctx, 0x3030, 0x2111), Some(0x2111), "blocked or not");
    PATH_FOOTPRINT.set(&mut ctx, 0);
    assert_eq!(wall_occupant(&mut ctx, 0x3030, 0x2111), None);
    for footprint in [2, 3] {
        PATH_FOOTPRINT.set(&mut ctx, footprint);
        assert_eq!(wall_occupant(&mut ctx, 0x3030, 0x2111), None, "nothing blocked");
        // In turn: the tile, the one to its left, above left, above.
        let order = [0x2010, 0x200f, 0x1f0f, 0x1f10];
        for t in order {
            rock(&mut ctx, t);
        }
        for (i, t) in order.into_iter().enumerate() {
            assert_eq!(wall_occupant(&mut ctx, 0x3030, 0x2010), Some(t as u32));
            // Under the unit's next place (its lower right tile is `next`) the tile is skipped.
            for d in [0, 1, 0x100, 0x101] {
                let next = (t + d) as u32;
                let covers = |t: u16| [0, 1, 0x100, 0x101].contains(&(next as i32 - t as i32));
                let want = order[i..].iter().find(|&&t| !covers(t)).map(|&t| t as u32);
                assert_eq!(wall_occupant(&mut ctx, next, 0x2010), want, "{t:#x} under {next:#x}");
            }
            crate::map::tiles::tile_flags_clear(&mut ctx, t as u32, 1);
        }
    }
    // At the left edge the tile to the left is none (it is blocked, as is all outside the map).
    assert_eq!(wall_occupant(&mut ctx, 0x3030, 0x1000), Some(0xffff));
}

#[test]
fn a_straight_way_is_blocked_only_by_listed_blockers() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    ROUTE_DEST.set(&mut ctx, 0x1014);
    assert!(reaches_dest(&mut ctx, HERE as u32));
    rock(&mut ctx, 0x1012);
    assert!(reaches_dest(&mut ctx, HERE as u32), "an obstacle not met yet");
    note_blocker(&mut ctx, 0x1012);
    assert!(!reaches_dest(&mut ctx, HERE as u32));
    assert!(reaches_dest(&mut ctx, 0x1014), "there already");
    // Off the map.
    ROUTE_DEST.set(&mut ctx, 0x1050);
    assert!(!reaches_dest(&mut ctx, 0x1013));
}

#[test]
fn a_unit_right_ahead_blocks_the_straight_way_and_is_listed() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    ROUTE_DEST.set(&mut ctx, 0x1014);
    put(&mut ctx, 6, OTHER, SOLDIER, 0x1012);
    occupy(&mut ctx, 6, 0x1012, 0, 0, 0, 0, 0);
    assert!(reaches_dest(&mut ctx, HERE as u32), "two tiles away");
    assert_eq!(blockers(&ctx), []);
    assert!(!reaches_dest(&mut ctx, 0x1011), "next to it");
    assert_eq!(blockers(&ctx), [0x4000 | 6 << 3]);
    assert!(!reaches_dest(&mut ctx, HERE as u32), "it is known now");
    // Rock right ahead does not block unless listed.
    ROUTE_DEST.set(&mut ctx, 0x2014);
    rock(&mut ctx, 0x2012);
    assert!(reaches_dest(&mut ctx, 0x2011));
}

#[test]
fn a_large_unit_is_stopped_by_what_any_of_its_tiles_meets() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    PATH_FOOTPRINT.set(&mut ctx, 2);
    ROUTE_DEST.set(&mut ctx, 0x1018);
    put(&mut ctx, 6, OTHER, SOLDIER, 0x0f13);
    occupy(&mut ctx, 6, 0x0f13, 0, 0, 0, 0, 0);
    // The unit stands in the row above its own.
    assert!(!reaches_dest(&mut ctx, 0x1012));
    assert_eq!(blockers(&ctx), [0x4000 | 6 << 3]);
    assert!(!reaches_dest(&mut ctx, HERE as u32));
    PATH_FOOTPRINT.set(&mut ctx, 1);
    assert!(reaches_dest(&mut ctx, HERE as u32));
}

#[test]
fn a_straight_way_of_255_steps_counts_as_there() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    listing(&mut ctx);
    MAP_WIDTH.set(&mut ctx, 256);
    ROUTE_DEST.set(&mut ctx, 0x10ff);
    let last = rockless_row(&mut ctx);
    assert!(reaches_dest(&mut ctx, 0x1000));
    // The tile before the last is still looked at, the last is not.
    rock(&mut ctx, last);
    note_blocker(&mut ctx, last as u32);
    assert!(reaches_dest(&mut ctx, 0x1000));
    rock(&mut ctx, last - 1);
    assert!(!reaches_dest(&mut ctx, 0x1000));
}

/// Opens row 0x10 over its whole width; returns its last tile.
fn rockless_row(ctx: &mut Ctx) -> u16 {
    for t in 0x1000..=0x10ff {
        crate::map::tiles::tile_flags_clear(ctx, t, 1);
        set_occupant(ctx, t, GROUND);
    }
    0x10ff
}

#[test]
fn turn_distance_wraps() {
    assert_eq!(turn_distance(1, 15, 16), 2);
    assert_eq!(turn_distance(15, 1, 16), 2);
    assert_eq!(turn_distance(0, 8, 16), 8);
    assert_eq!(turn_distance(11, 0, 12), 1);
    assert_eq!(turn_distance(3, 9, 12), 6);
}

#[test]
fn footprint_tiles_skip_the_map_edge() {
    assert_eq!(footprint_tiles(0x0505, true), vec![0x0505]);
    assert_eq!(footprint_tiles(0x0505, false), vec![0x0505, 0x0504, 0x0405, 0x0404]);
    assert_eq!(footprint_tiles(0x0500, false), vec![0x0500, 0x0400]);
    assert_eq!(footprint_tiles(0x0005, false), vec![0x0005, 0x0004]);
    assert_eq!(footprint_tiles(0x0100, false), vec![0x0100, 0x0000]);
    assert_eq!(footprint_tiles(0x0101, false), vec![0x0101, 0x0100, 0x0001, 0x0000]);
}

#[test]
fn the_own_word_comes_from_what_the_unit_stands_on() {
    let mut b = terrain();
    let mut ctx = b.ctx();
    rock_wall(&mut ctx, 0x0e..=0x13);
    let u = ask(&mut ctx, SOLDIER, HERE, THERE, 0, 0);
    // Standing on the region of the rocks (a unit dropped there), it does not see them as blockers
    // and "reaches" the target after one step.
    assert_eq!(u.saved_occupants(&ctx, 0), GROUND);
    u.set_saved_occupants(&mut ctx, 0, ROCK);
    next_random(&mut ctx, |r| r & 3 == 0);
    assert_eq!(planned(&mut ctx), (1, vec![0x0f10]));
    assert_eq!(unit(&ctx, SLOT as u32).saved_occupants(&ctx, 0), ROCK);
}

#[test]
fn the_route_state_is_saved_field_by_field() {
    const FILE: u32 = 0x54_0000;
    const OUT: u32 = 0xe0_0000;
    let mut b = terrain();
    let mut ctx = b.ctx();
    ask(&mut ctx, SOLDIER, HERE, THERE, 5, 6);
    ROUTE_DONE.set(&mut ctx, 1);
    SELECTION_FLAG_B.set(&mut ctx, 2);
    ROUTE_TARGET.set(&mut ctx, 0x1234);
    let fill = FILL_MAP_PTR.get(&ctx);
    ctx.wr8(fill + 0xffff, 9);
    // A binary stream open for writing whose buffer takes everything (its lock routines are bare
    // returns).
    for lock in [0x49_90d0, 0x49_90d4] {
        ctx.wr32(lock, 0x48_e7cc);
    }
    for (field, v) in [(0, OUT), (4, 0), (8, OUT), (0xc, 0x42), (0x14, 0x8_0000)] {
        ctx.wr32(FILE + field, v);
    }
    savefile::OPEN_FILE.set(&mut ctx, FILE);
    save_state(&mut ctx);
    assert_eq!(ctx.rd32(FILE + 4), 0x20000 + 0x10000 + 0x200 + 17, "bytes written");
    let word = 0x4000 | SLOT << 3;
    assert_eq!((ctx.rd16(OUT + 0x1010 * 2), ctx.rd16(OUT + 0x1011 * 2)), (word, GROUND));
    let at = OUT + 0x20000;
    assert_eq!((ctx.rd8(at + 0xfffe), ctx.rd8(at + 0xffff)), (0, 9));
    let at = at + 0x10000;
    assert_eq!((ctx.rd8(at), ctx.rd8(at + 0xff), ctx.rd8(at + 0x100), ctx.rd8(at + 0x1ff)), (0xff, 0xff, 1, 1));
    let mut rest = [0; 17];
    ctx.rd_bytes(at + 0x200, &mut rest);
    // The fallback switches, the unit, the flags, the unit again, the start and the target; the
    // stand-in tile is saved as a dword and takes the result code after it along.
    assert_eq!(rest, [5, 6, 1, 0, 1, 2, 1, 1, 0, 0x10, 0x10, 0x14, 0x10, 0x34, 0x12, 1, 0]);
}
