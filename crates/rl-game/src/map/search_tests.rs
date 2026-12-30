//! Tests of the searches and lookups of [`super`] and [`super::tiles`] that the other test files
//! leave: the free tile of a class, tiles near a unit, occupants, the flood fill and the pan.

use super::tiles::find_free_tile_for_class;
use super::*;
use crate::layout::buildings::Building;
use crate::layout::units::unit;
use crate::port::testing::FlatBackend;
use crate::units::test_world::{put, world};

fn tile(x: i32, y: i32) -> u16 {
    ((y << 8) | x) as u16
}

/// Unit 1 (type 1) far away; class 5 takes the tiles of `open`, all others hold class 9.
fn class_world(open: &[(i32, i32)]) -> FlatBackend {
    let mut b = world();
    let c = &mut b.ctx();
    put(c, 1, 0, 1, tile(40, 40));
    for x in 0..64 {
        for y in 0..64 {
            let a = TILE_CLASS_PTR.get(c) + tile(x, y) as u32;
            c.wr8(a, if open.contains(&(x, y)) { 0 } else { 9 });
        }
    }
    b
}

/// The tile found around (`x`, `y`) without the stale upper words.
fn found(open: &[(i32, i32)], x: i32, y: i32) -> u16 {
    let mut b = class_world(open);
    find_free_tile_for_class(&mut b.ctx(), tile(x, y) as u32, 5, 1) as u16
}

#[test]
fn a_free_tile_of_a_class_is_searched_ring_by_ring_to_radius_5() {
    assert_eq!(found(&[(10, 10), (11, 10)], 10, 10), tile(10, 10));
    assert_eq!(found(&[], 10, 10), 0xffff);
    assert_eq!(found(&[(11, 9), (9, 10)], 10, 10), tile(11, 9));
    assert_eq!(found(&[(11, 9), (9, 9)], 10, 10), tile(9, 9));
    assert_eq!(found(&[(10, 9), (9, 10)], 10, 10), tile(9, 10));
    assert_eq!(found(&[(10, 9), (10, 11)], 10, 10), tile(10, 9));
    assert_eq!(found(&[(10, 11), (9, 11)], 10, 10), tile(10, 11));
    assert_eq!(found(&[(8, 8), (10, 11)], 10, 10), tile(10, 11));
    assert_eq!(found(&[(15, 15)], 10, 10), tile(15, 15));
    assert_eq!(found(&[(16, 10)], 10, 10), 0xffff);
    assert_eq!(found(&[(10, 5)], 10, 10), tile(10, 5));
    assert_eq!(found(&[(10, 15)], 10, 10), tile(10, 15));
}

#[test]
fn the_class_search_respects_the_edges_the_class_and_the_unit() {
    // Off the 256 by 256 grid: the index of column -1 is column 255 of the row above.
    assert_eq!(found(&[(63, 4)], 0, 5), 0xffff);
    assert_eq!(found(&[(1, 1)], 0, 0), tile(1, 1));
    let mut b = class_world(&[(11, 10), (12, 10)]);
    let c = &mut b.ctx();
    let flags = TILE_FLAGS_PTR.get(c) + tile(11, 10) as u32;
    c.wr8(flags, 1);
    assert_eq!(find_free_tile_for_class(c, tile(10, 10) as u32, 5, 1) as u16, tile(12, 10), "blocked");
    c.wr8(flags, 0);
    let a = TILE_CLASS_PTR.get(c) + tile(11, 10) as u32;
    let aux = TILE_AUX_PTR.get(c) + tile(11, 10) as u32;
    c.wr8(a, 5);
    c.wr8(aux, 0x1f);
    assert_eq!(find_free_tile_for_class(c, tile(10, 10) as u32, 5, 1) as u16, tile(12, 10), "a full marker");
}

#[test]
fn each_ring_draws_a_number_and_the_columns_return_stale_words() {
    let mut b = class_world(&[(12, 10)]);
    let c = &mut b.ctx();
    c.state_mut().rng.seed = 99;
    let at = c.sp() - 4 - 0x22;
    c.wr16(at, 0xbeef);
    assert_eq!(find_free_tile_for_class(c, tile(10, 10) as u32, 5, 1), 0xbeef_0000 | tile(12, 10) as u32);
    let after = c.state().rng.seed;
    c.state_mut().rng.seed = 99;
    for _ in 0..2 {
        crate::rng::rand(c);
    }
    assert_eq!(c.state().rng.seed, after, "two rings were searched");
    let mut b = class_world(&[(8, 10)]);
    let c = &mut b.ctx();
    let at = c.sp() - 4 - 0x16;
    c.wr16(at, 0xfeed);
    assert_eq!(find_free_tile_for_class(c, tile(10, 10) as u32, 5, 1), 0xfeed_0000 | tile(8, 10) as u32);
}

/// `unit_near_tile` for unit 1 on `here`, as (AL, the answer's register), for the argument tile.
fn near(c: &mut Ctx, here: u16, there: u16, mode: u8, same: u8) -> u8 {
    unit(c, 1).set_tile(c, here);
    unit_near_tile(c, 1, there as u32, mode, same).0 as u8
}

#[test]
fn a_unit_is_near_its_tile_and_the_three_before_it() {
    let mut b = world();
    let c = &mut b.ctx();
    put(c, 1, 0, 1, 0);
    let here = tile(10, 10);
    for (dx, dy, hit) in [(0, 0, 1), (-1, 0, 1), (-1, -1, 1), (0, -1, 1), (1, 0, 0), (0, 1, 0), (1, -1, 0), (-2, 0, 0)]
    {
        let there = tile(10 + dx, 10 + dy);
        assert_eq!(near(c, here, there, 0, 0), hit, "{dx},{dy}");
        assert_eq!(near(c, here, there, 0, 1), (dx == 0 && dy == 0) as u8, "same tile only at {dx},{dy}");
    }
}

#[test]
fn some_modes_and_dead_units_never_match() {
    let mut b = world();
    let c = &mut b.ctx();
    let u = put(c, 1, 0, 1, 0x0a0a);
    let record = u.address(c) & !0xff;
    for (unit_mode, mode, hit) in [(0x32, 1, false), (0x32, 2, true), (0, 2, false), (0, 1, true)] {
        u.set_mode(c, unit_mode);
        let got = unit_near_tile(c, 1, 0x0a0a, mode, 1).0;
        assert_eq!(got, if hit { 1 } else { record }, "unit mode {unit_mode} mode {mode}");
    }
    u.set_mode(c, 1);
    u.set_state(c, 0xe);
    assert_eq!(near(c, 0x0a0a, 0x0a0a, 0, 1), 0);
}

#[test]
fn occupants_are_compared_by_what_they_stand_for() {
    let mut b = world();
    let c = &mut b.ctx();
    let cell = |c: &mut Ctx, t: u16, v: u16| {
        let a = TILE_OCCUPANT_PTR.get(c) + t as u32 * 2;
        c.wr16(a, v);
    };
    // Building 2 word 3 and unit 5 word 1.
    Building::at(2).set_slots(c, 3, 0x77);
    unit(c, 5).set_saved_occupants(c, 1, 0x77);
    cell(c, 0, 0x8000 | 2 << 5 | 3);
    cell(c, 1, 0x4000 | 5 << 3 | 1);
    cell(c, 2, 0x77);
    cell(c, 3, 0x78);
    assert_eq!(same_occupant(c, 0, 1) as u8, 1);
    assert_eq!(same_occupant(c, 1, 2) as u8, 1);
    assert_eq!(same_occupant(c, 2, 3) as u8, 0);
    assert_eq!(same_occupant(c, 3, 0) as u8, 0);
}

#[test]
fn tiles_off_the_map_hold_nothing_in_common() {
    let mut b = world();
    let c = &mut b.ctx();
    assert_eq!(same_occupant(c, 0, 0) as u8, 1);
    for (a, b) in [(64, 0), (0, 64), (64 << 8, 0), (0, 64 << 8), (63 << 8, 64 << 8)] {
        assert_eq!(same_occupant(c, a, b) as u8, 0, "{a:#x} {b:#x}");
    }
}

#[test]
fn the_flood_fill_gives_the_joined_area_the_new_value() {
    let mut b = world();
    let c = &mut b.ctx();
    let map = FILL_MAP_PTR.get(c);
    // A wall down column 3, open at nothing; column 0 to 2 are the area.
    for y in 0..64 {
        c.wr8(map + tile(3, y) as u32, 1);
    }
    flood_fill(c, tile(1, 1), 0);
    assert_eq!(c.rd8(map + tile(1, 1) as u32), 0, "value 0 does nothing");
    flood_fill(c, tile(1, 1), 7);
    for y in 0..64 {
        assert_eq!([0, 2, 3, 4].map(|x| c.rd8(map + tile(x, y) as u32)), [7, 7, 1, 0], "row {y}");
    }
}

#[test]
fn the_flood_fill_stops_when_its_queue_is_full() {
    let mut b = world();
    let c = &mut b.ctx();
    MAP_WIDTH.set(c, 256);
    MAP_HEIGHT.set(c, 256);
    let map = FILL_MAP_PTR.get(c);
    flood_fill(c, 0x8080, 5);
    let filled = (0..0x10000).filter(|&t| c.rd8(map + t) == 5).count();
    assert!((500..0x8000).contains(&filled), "{filled}");
}

#[test]
fn a_pan_moves_one_step_in_each_direction_that_fits() {
    let mut b = world();
    let c = &mut b.ctx();
    VIEW_W.set(c, 4);
    VIEW_H.set(c, 3);
    MAP_WIDTH.set(c, 20);
    MAP_HEIGHT.set(c, 20);
    let (px, py) = (0x60_0000, 0x60_0002);
    let moves = [(-1i16, -1i16), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];
    for (mode, (dx, dy)) in (1..).zip(moves) {
        c.wr16(px, 5);
        c.wr16(py, 5);
        pan_steps(c, px, py, mode, 1);
        assert_eq!((c.rd16(px) as i16 - 5, c.rd16(py) as i16 - 5), (dx, dy), "mode {mode}");
    }
    for mode in [0, 9] {
        c.wr16(px, 5);
        pan_steps(c, px, py, mode, 1);
        assert_eq!(c.rd16(px), 5);
    }
    // At the corners nothing moves past the edge.
    c.wr16(px, 0);
    c.wr16(py, 0);
    pan_steps(c, px, py, 1, 3);
    assert_eq!((c.rd16(px), c.rd16(py)), (0, 0));
    c.wr16(px, 16);
    c.wr16(py, 17);
    pan_steps(c, px, py, 5, 1);
    assert_eq!((c.rd16(px), c.rd16(py)), (16, 17));
}
