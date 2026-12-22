//! Tests of [`super`]: markers on a tile, the fog discs, the ring search for a free tile and the
//! periodic spread, on the synthetic 64 by 64 map of [`crate::units::test_world`].

use super::*;
use crate::layout::RNG_SEED;
use crate::layout::map::{FOG_COUNTS, PLANE_PTRS, TILE_AUX_PTR, TILE_CLASS_PTR, TILE_FLAGS_PTR, TILE_IMAGES_PTR};
use crate::layout::misc::PERIODIC_FLAG;
use crate::port::testing::FlatBackend;
use crate::rules::{Profile, Rules};
use crate::units::test_world::{put, world};

fn tile(x: i32, y: i32) -> u16 {
    ((y << 8) | x) as u16
}

fn class(ctx: &Ctx, t: u16) -> u8 {
    ctx.rd8(TILE_CLASS_PTR.get(ctx) + t as u32)
}

fn set_class(ctx: &mut Ctx, t: u16, v: u8) {
    let a = TILE_CLASS_PTR.get(ctx) + t as u32;
    ctx.wr8(a, v);
}

/// The tiles of the map within `limit` (squared distance) of (`x`, `y`), as the discs take them.
fn disc(x: i32, y: i32, limit: i32) -> Vec<u16> {
    let mut all = vec![];
    for ty in 0..64 {
        for tx in 0..64 {
            if (tx - x).pow(2) + (ty - y).pow(2) <= limit {
                all.push(tile(tx, ty));
            }
        }
    }
    all
}

#[test]
fn markers_are_added_one_by_one_or_as_a_heap() {
    for profile in [Profile::Original, Profile::Fixed] {
        let mut b = world();
        b.rules = Rules { profile };
        let c = &mut b.ctx();
        add_markers(c, tile(5, 5), 1, 3);
        assert_eq!((class(c, tile(5, 5)), c.rd8(TILE_AUX_PTR.get(c) + 0x505)), (0x43, 3), "{profile:?}");
        add_markers(c, tile(6, 5), 1, 0);
        assert_eq!(class(c, tile(6, 5)), 0);
    }
}

#[test]
fn c26_a_heap_of_markers_spills_over_instead_of_looping() {
    let mut b = world();
    b.rules = Rules { profile: Profile::Fixed };
    let c = &mut b.ctx();
    add_markers(c, tile(5, 5), 0, 0x25);
    let total: u32 = (0..64 * 64)
        .map(|i| tile(i % 64, i / 64))
        .filter(|&t| class(c, t) == 0x42)
        .map(|t| c.rd8(TILE_AUX_PTR.get(c) + t as u32) as u32)
        .sum();
    assert_eq!(total, 0x25);
}

/// Clears the edges of the disc of `radius` around (`x`, `y`) on a plane of set bytes, and returns
/// the tiles that lost their own bit 0x10.
fn cleared(x: i32, y: i32, radius: u32) -> Vec<u16> {
    let mut b = world();
    let c = &mut b.ctx();
    let plane = PLANE_PTRS.get(c, 0);
    for i in 0..0x4000 {
        c.wr8(plane + i, 0x1f);
    }
    clear_disc(c, tile(x, y), radius, 0);
    disc(0, 0, i32::MAX).into_iter().filter(|&t| c.rd8(plane + t as u32) & 0x10 == 0).collect()
}

#[test]
fn a_cleared_disc_is_one_tile_wider_than_the_radius_and_clipped_to_the_map() {
    // Radius 0 clears a disc of radius 1 (limit 1), radius 1 one of radius 2 (limit 5).
    assert_eq!(cleared(20, 30, 0), disc(20, 30, 1));
    assert_eq!(cleared(20, 30, 1), disc(20, 30, 5));
    assert_eq!(cleared(20, 30, 3), disc(20, 30, 17));
    assert_eq!(cleared(0, 0, 2), disc(0, 0, 10));
    assert_eq!(cleared(63, 63, 2), disc(63, 63, 10));
}

/// The tiles that have a watcher of clan 0.
fn watched(ctx: &Ctx) -> Vec<u16> {
    let counts = FOG_COUNTS.get(ctx, 0);
    disc(0, 0, i32::MAX).into_iter().filter(|&t| ctx.rd8(counts + t as u32) != 0).collect()
}

#[test]
fn watchers_are_added_to_a_disc_and_taken_off_again() {
    for (x, y, radius, limit) in
        [(20, 30, 0, 0), (20, 30, 1, 1), (20, 30, 2, 5), (20, 30, 3, 10), (0, 0, 2, 5), (63, 63, 3, 10)]
    {
        let mut b = world();
        let c = &mut b.ctx();
        watch_disc(c, tile(x, y), radius, 0);
        assert_eq!(watched(c), disc(x, y, limit), "radius {radius} at {x},{y}");
        watch_disc(c, tile(x, y), radius, 0);
        assert_eq!(c.rd8(FOG_COUNTS.get(c, 0) + tile(x, y) as u32), 2);
        unwatch_disc(c, tile(x, y), radius, 0);
        assert_eq!(watched(c), disc(x, y, limit));
        unwatch_disc(c, tile(x, y), radius, 0);
        assert_eq!(watched(c), []);
    }
}

/// A unit of type 1 far away, and the tiles of `open` of class 0x10 (all others of class 0).
fn search_world(open: &[(i32, i32)]) -> FlatBackend {
    let mut b = world();
    let c = &mut b.ctx();
    put(c, 1, 0, 1, tile(40, 40));
    for &(x, y) in open {
        set_class(c, tile(x, y), 0x10);
    }
    b
}

/// The tile found around (`x`, `y`) on rings up to `radius`, without the stale upper words.
fn found(open: &[(i32, i32)], x: i32, y: i32, radius: u32) -> u16 {
    let mut b = search_world(open);
    find_free_tile(&mut b.ctx(), tile(x, y) as u32, radius, 0x10, 0x10, 1) as u16
}

#[test]
fn the_tile_itself_comes_first_then_the_rings_in_order() {
    assert_eq!(found(&[(10, 10), (11, 10)], 10, 10, 3), tile(10, 10));
    assert_eq!(found(&[], 10, 10, 3), 0xffff);
    // Within a ring, row by row: left, right, then the tiles above and below.
    assert_eq!(found(&[(11, 9), (9, 10)], 10, 10, 3), tile(11, 9));
    assert_eq!(found(&[(11, 9), (9, 9)], 10, 10, 3), tile(9, 9));
    assert_eq!(found(&[(10, 9), (9, 10)], 10, 10, 3), tile(9, 10));
    assert_eq!(found(&[(10, 9), (10, 11)], 10, 10, 3), tile(10, 9));
    assert_eq!(found(&[(10, 11), (9, 11)], 10, 10, 3), tile(10, 11));
    // A nearer ring wins.
    assert_eq!(found(&[(8, 8), (10, 11)], 10, 10, 3), tile(10, 11));
    assert_eq!(found(&[(12, 12)], 10, 10, 2), tile(12, 12));
    assert_eq!(found(&[(13, 10)], 10, 10, 2), 0xffff);
    assert_eq!(found(&[(10, 7)], 10, 10, 3), tile(10, 7));
    assert_eq!(found(&[(10, 13)], 10, 10, 3), tile(10, 13));
}

#[test]
fn the_search_stops_at_the_map_edges() {
    // Columns and rows off the map are not looked at, although the index wraps into other tiles.
    assert_eq!(found(&[(63, 4)], 0, 5, 1), 0xffff);
    assert_eq!(found(&[(0, 6)], 63, 5, 1), 0xffff);
    let mut b = search_world(&[]);
    let c = &mut b.ctx();
    set_class(c, tile(5, 64), 0x10);
    assert_eq!(find_free_tile(c, tile(5, 63) as u32, 1, 0x10, 0x10, 1), 0xffff);
    assert_eq!(found(&[(1, 1)], 0, 0, 1), tile(1, 1));
    assert_eq!(found(&[(62, 62)], 63, 63, 1), tile(62, 62));
}

#[test]
fn a_tile_must_be_of_the_class_range_and_free_for_the_unit() {
    let mut b = search_world(&[(11, 10), (12, 10)]);
    let c = &mut b.ctx();
    let flags = TILE_FLAGS_PTR.get(c) + tile(11, 10) as u32;
    c.wr8(flags, 1);
    assert_eq!(find_free_tile(c, tile(10, 10) as u32, 3, 0x10, 0x10, 1) as u16, tile(12, 10));
    c.wr8(flags, 0);
    assert_eq!(find_free_tile(c, tile(10, 10) as u32, 3, 0x10, 0x10, 1) as u16, tile(11, 10));
    assert_eq!(find_free_tile(c, tile(10, 10) as u32, 3, 0x11, 0x20, 1), 0xffff);
    assert_eq!(find_free_tile(c, tile(10, 10) as u32, 3, 1, 0xf, 1), 0xffff);
}

#[test]
fn ground_is_searched_below_the_radius_only() {
    for (ring, radius, hit) in [(1, 1, false), (1, 2, true), (2, 2, false), (2, 3, true)] {
        let mut b = search_world(&[]);
        let c = &mut b.ctx();
        set_class(c, tile(10 + ring, 10), 0x1e);
        let want = if hit { tile(10 + ring, 10) as u32 } else { 0xffff };
        assert_eq!(find_free_ground(c, tile(10, 10) as u32, radius, 1) & 0xffff, want, "ring {ring} radius {radius}");
    }
    for (class, hit) in [(0x1d, false), (0x1e, true), (0x35, true), (0x36, false)] {
        let mut b = search_world(&[]);
        let c = &mut b.ctx();
        set_class(c, tile(10, 10), class);
        assert_eq!(find_free_ground(c, tile(10, 10) as u32, 2, 1) == tile(10, 10) as u32, hit, "class {class:#x}");
    }
}

#[test]
fn side_columns_return_the_stale_words_of_the_frame() {
    // The words the original leaves in its frame: the left and right columns report different ones.
    for (dx, off) in [(-1, 0x1a), (1, 0x1e)] {
        let mut b = search_world(&[]);
        let c = &mut b.ctx();
        set_class(c, tile(10 + dx, 10), 0x1e);
        // The direct call reserves the return address below the test's ESP; the frame is 0x44.
        let at = c.sp() - 4 - 0x44 + off;
        c.wr16(at, 0xbeef);
        assert_eq!(find_free_ground(c, tile(10, 10) as u32, 2, 1), 0xbeef_0000 | tile(10 + dx, 10) as u32);
    }
    for (dx, off) in [(-1, 0x12), (1, 0xe)] {
        let mut b = search_world(&[(10 + dx, 10)]);
        let c = &mut b.ctx();
        let sp = c.sp();
        c.wr32(sp + 4, 1);
        c.wr16(sp - 0x3c + off, 0xfeed);
        assert_eq!(find_free_tile_port(c, tile(10, 10) as u32, 2, 0x10, 0x10), 0xfeed_0000 | tile(10 + dx, 10) as u32);
    }
    // Top and bottom rows keep the upper half of the start tile instead.
    for dy in [-1, 1] {
        let mut b = search_world(&[(10, 10 + dy)]);
        let c = &mut b.ctx();
        let found = find_free_ground(c, 0x0001_0000 | tile(10, 10) as u32, 2, 1);
        assert_eq!(found, 0xffff, "class 0x10 is not ground");
        set_class(c, tile(10, 10 + dy), 0x1e);
        let found = find_free_ground(c, 0x0001_0000 | tile(10, 10) as u32, 2, 1);
        assert_eq!(found, 0x0001_0000 | tile(10, 10 + dy) as u32);
    }
}

const SEED: u32 = 4321;

/// Row 10 of the map all of class `class`, the flag set and `SEED` drawn from.
fn spread_world(class: u8, row: u16) -> FlatBackend {
    let mut b = world();
    let c = &mut b.ctx();
    for x in 0..256 {
        set_class(c, (row << 8) + x, class);
    }
    RNG_SEED.set(c, SEED);
    SPREAD_ROW.set(c, row);
    PERIODIC_FLAG.set(c, 1);
    b
}

/// What the spread does to columns 1 to 254 of a row of `class` (with no open ground around),
/// drawing from the same seed: 1 cleared, 2 raised, 0 kept.
fn expected(class: u8) -> Vec<u8> {
    let mut b = FlatBackend::default();
    let c = &mut b.ctx();
    RNG_SEED.set(c, SEED);
    (1..255)
        .map(|_| {
            if class == 0x1c {
                crate::rng::rand(c);
                return 0;
            }
            if !(0x1d..=0x34).contains(&class) || !crate::rng::rand(c).is_multiple_of(10) {
                return 0;
            }
            if !((0x1d..0x28).contains(&class) || (0x29..0x34).contains(&class)) {
                return 1;
            }
            let step = (0x24..0x28).contains(&class) || (0x30..0x34).contains(&class);
            if !step || crate::rng::rand(c).is_multiple_of(5) { 2 } else { 0 }
        })
        .collect()
}

#[test]
fn the_spread_clears_or_raises_classes_by_their_range() {
    for class_in_row in [0x1b, 0x1d, 0x23, 0x24, 0x27, 0x28, 0x29, 0x2f, 0x30, 0x33, 0x34, 0x35] {
        let mut b = spread_world(class_in_row, 10);
        let c = &mut b.ctx();
        spread_row(c);
        let want = expected(class_in_row);
        // Columns 0 and 255 are not processed.
        for x in 1..255 {
            let new = class(c, tile(x, 10));
            let w = match want[x as usize - 1] {
                1 => 0,
                2 => class_in_row + 1,
                _ => class_in_row,
            };
            assert_eq!(new, w, "class {class_in_row:#x} at column {x}");
        }
        assert_eq!((class(c, tile(0, 10)), class(c, tile(255, 10))), (class_in_row, class_in_row));
        assert_eq!(SPREAD_ROW.get(c), 11);
        assert_eq!(PERIODIC_FLAG.get(c), 1);
        // The table has to show both a change and no change for a meaningful range.
        if (0x1d..=0x34).contains(&class_in_row) {
            assert!(want.iter().any(|&w| w != 0), "{class_in_row:#x}");
        }
    }
}

#[test]
fn a_class_1c_tile_may_seed_a_marker_next_to_it() {
    let mut b = spread_world(0x1c, 10);
    let c = &mut b.ctx();
    // Open ground below the row.
    for x in 0..256 {
        let a = TILE_IMAGES_PTR.get(c) + tile(x, 11) as u32 * 2;
        c.wr16(a, 0x9d);
    }
    spread_row(c);
    let marked = (1..255).filter(|&x| matches!(class(c, tile(x, 11)), 0x1d | 0x29)).count();
    assert!((25..80).contains(&marked), "one in five of 254 columns: {marked}");
    assert!((1..255).all(|x| class(c, tile(x, 10)) == 0x1c));
}

#[test]
fn the_last_row_ends_the_spread() {
    let mut b = spread_world(0, 255);
    let c = &mut b.ctx();
    spread_row(c);
    assert_eq!((SPREAD_ROW.get(c), PERIODIC_FLAG.get(c)), (1, 0));
    // Without the flag, row 1 does nothing; a later row still runs.
    spread_row(c);
    assert_eq!(SPREAD_ROW.get(c), 1);
    SPREAD_ROW.set(c, 2);
    spread_row(c);
    assert_eq!(SPREAD_ROW.get(c), 3);
}
