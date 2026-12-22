//! Tests of [`super::ghosts`]: the table of building sites, the footprints around them, and what
//! makes a footprint free or taken.

use super::ghosts::*;
use super::test_world::*;
use crate::layout::ai::{SITE_COUNT, SITE_MASKS, SITE_OCCUPANTS, SITE_TILES};
use crate::layout::buildings::{BuildingFootprint, OWNER_UNDER_CONSTRUCTION};
use crate::layout::map::{TILE_IMAGES_PTR, TILE_OCCUPANT_PTR};
use crate::layout::objectives::Zone;
use crate::port::{Ctx, Mem};

/// The building type of most tests: 2 by 2 tiles.
const HOUSE: u8 = 3;

/// Lays out free sites as (tile, mask).
fn sites(ctx: &mut Ctx, all: &[(u16, u32)]) {
    SITE_COUNT.set(ctx, all.len() as u16);
    for (i, &(tile, mask)) in (0..).zip(all) {
        SITE_TILES.set(ctx, i, tile);
        SITE_MASKS.set(ctx, i, mask);
        SITE_OCCUPANTS.set(ctx, i, 0xff);
    }
}

fn occupants<const N: usize>(ctx: &Ctx) -> [u8; N] {
    std::array::from_fn(|i| SITE_OCCUPANTS.get(ctx, i as u32))
}

fn size(ctx: &mut Ctx, kind: u8, width: u16, height: u16) {
    let fp = BuildingFootprint::at(kind as u32);
    fp.set_width(ctx, width);
    fp.set_height(ctx, height);
}

fn set_image(ctx: &mut Ctx, tile: u16, image: u16) {
    ctx.wr16(TILE_IMAGES_PTR.get(ctx) + tile as u32 * 2, image);
}

/// Every tile can be built on.
fn buildable_map(ctx: &mut Ctx) {
    for t in 0..=0xffff {
        set_image(ctx, t, 0x15d);
    }
}

#[test]
fn a_site_is_claimed_and_released_by_its_tile() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    sites(c, &[(0x1010, 0), (0xffff, 0), (0x1212, 0), (0x1212, 0)]);
    assert_eq!(claim(c, AI, 0x1212), 1);
    assert_eq!(occupants(c), [0xff, 0xff, AI, 0xff], "only the first site on the tile");
    assert_eq!([0, 1, 2, 3].map(|i| is_free(c, i)), [1, 1, 0, 1]);
    assert_eq!(claim(c, OTHER, 0x1010), 1);
    release(c, 0x1010);
    assert_eq!(occupants(c), [0xff, 0xff, AI, 0xff]);
    release(c, 0x1313);
    assert_eq!(occupants(c), [0xff, 0xff, AI, 0xff], "no site there");
    release(c, 0x1212);
    assert_eq!(occupants(c), [0xff; 4]);
}

#[test]
fn a_claim_needs_a_site_in_use() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    sites(c, &[(0xffff, 0), (0x1010, 0), (0x1111, 0)]);
    SITE_COUNT.set(c, 2);
    assert_eq!((claim(c, AI, 0xffff), claim(c, AI, 0x1111)), (0, 0));
    assert_eq!(occupants(c), [0xff; 3]);
    // Above the answer the register shows twice the index the scan came to.
    sites(c, &[(0x1010, 0); 200]);
    SITE_TILES.set(c, 150, 0x1212);
    assert_eq!((claim(c, AI, 0x1111), claim(c, AI, 0x1212)), (400 & !0xff, 300 & !0xff | 1));
}

#[test]
fn the_next_site_without_the_bit_is_found() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    sites(c, &[(0x1010, 0b100), (0xffff, 0), (0x1212, 0b010), (0x1414, 0)]);
    assert_eq!([0, 1, 2, 5].map(|bit| nearest(c, 0, bit)), [0, 0, 2, 0]);
    assert_eq!([0, 1, 2, 3, 4].map(|start| nearest(c, start, 1)), [0, 3, 3, 3, 0xffff]);
    assert_eq!(nearest(c, 0, 32 + 2), 2, "the bit is taken modulo 32");
    assert_eq!(nearest(c, 0, 16 + 2), 0, "and not less");
    assert_eq!([0, 2, 3].map(|i| tile(c, i)), [0x1010, 0x1212, 0x1414]);
}

#[test]
fn a_site_under_a_building_is_passed_over() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    sites(c, &[(0x1010, 0), (0x1212, 1 << HOUSE), (0x1414, 0), (0x1616, 0)]);
    assert_eq!(nearest_free(c, 0, HOUSE), 0);
    // It covers the site with its last tile.
    build(c, 1, OTHER, HOUSE, 0x1010 - 0x101);
    assert_eq!(nearest_free(c, 0, HOUSE), 2, "the second is not for the type");
    assert_eq!(nearest(c, 0, HOUSE), 0, "which does not look at buildings");
    let second = build(c, 2, AI, HOUSE, 0x1414);
    assert_eq!(nearest_free(c, 0, HOUSE), 3);
    build(c, 3, AI, HOUSE, 0x1616);
    assert_eq!(nearest_free(c, 0, HOUSE), 0xffff);
    second.set_state(c, 0);
    assert_eq!(nearest_free(c, 0, HOUSE), 2, "torn down");
}

#[test]
fn the_middle_of_a_building_and_its_site_belong_together() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    sites(c, &[(0x1010, 0), (0x2030, 0)]);
    for (width, height, centre) in [(1, 1, 0x2030), (2, 2, 0x2131), (5, 3, 0x2132), (3, 6, 0x2331)] {
        size(c, HOUSE, width, height);
        assert_eq!(centre_tile(c, 1, HOUSE), centre, "{width} by {height}");
        assert_eq!(from_centre_tile(c, centre, HOUSE), 0x2030, "{width} by {height}");
    }
}

#[test]
fn a_building_blocks_the_tiles_its_mask_marks() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // 3 wide and 2 high; it stands on the tiles 1, 2 and 3 of the six.
    build(c, 7, AI, 8, 0x1020);
    size(c, 8, 3, 2);
    for (i, on) in (0..).zip([0, 1, 1, 1, 0, 0]) {
        c.wr8(MASK_8 + i, on);
    }
    let row = |c: &mut Ctx, from: u16| [0, 1, 2, 3].map(|x| tile_blocked(c, 7, from + x) & 0xff);
    assert_eq!((row(c, 0x1020), row(c, 0x1120)), ([0, 1, 1, 0], [1, 0, 0, 0]));
    assert_eq!((row(c, 0x0f20), row(c, 0x1220)), ([0; 4], [0; 4]));
    // The upper bits are what the scan had last: the tile asked for.
    assert_eq!(tile_blocked(c, 7, 0x1234), 0x1200);
}

#[test]
fn a_footprint_is_free_on_open_ground() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    buildable_map(c);
    size(c, HOUSE, 3, 2);
    let free = |c: &mut Ctx| site_is_free(c, HOUSE as u32, 0x1010) & 0xff;
    assert_eq!(free(c), 1);
    // Its tiles are 0x0f0f to 0x0f11 and 0x100f to 0x1011.
    for t in [0x0f0f, 0x0f11, 0x100f, 0x1011] {
        set_image(c, t, 0x15c);
        assert_eq!(free(c), 0, "tile {t:#x}");
        set_image(c, t, 0x1a4);
        assert_eq!(free(c), 1, "the last image one can build on");
    }
    for t in [0x0f0e, 0x0f12, 0x100e, 0x1012, 0x0e10, 0x1110] {
        set_image(c, t, 0);
    }
    assert_eq!(free(c), 1, "the tiles around do not matter");
}

#[test]
fn a_footprint_may_overlap_the_open_part_of_a_building() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    buildable_map(c);
    size(c, HOUSE, 2, 2);
    // The new one takes 0x0f0f to 0x1010; the old one has its top left corner on 0x1010.
    build(c, 5, HUMAN, 8, 0x1010);
    stand(c, 5, 0x1010);
    assert_eq!(site_is_free(c, HOUSE as u32, 0x1010) & 0xff, 0);
    c.wr8(MASK_8, 0);
    assert_eq!(site_is_free(c, HOUSE as u32, 0x1010) & 0xff, 1, "nothing stands on that corner");
    assert_eq!(site_is_free(c, HOUSE as u32, 0x1011) & 0xff, 0);
}

#[test]
fn a_footprint_has_to_stay_on_the_map() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    buildable_map(c);
    let free = |c: &mut Ctx, centre| site_is_free(c, HOUSE as u32, centre) & 0xff;
    size(c, HOUSE, 4, 2);
    assert_eq!((free(c, 0x0102), free(c, 0x0101), free(c, 0x0002)), (1, 0, 0), "left and top");
    size(c, HOUSE, 5, 1);
    // The original allows one column and one row too many: here the last column is number 0x100.
    assert_eq!((free(c, 0x10fd), free(c, 0x10fe), free(c, 0x10ff)), (1, 1, 0), "right");
    size(c, HOUSE, 1, 5);
    assert_eq!((free(c, 0xfd10), free(c, 0xfe10), free(c, 0xff10)), (1, 1, 0), "bottom");
}

#[test]
fn c30_a_footprint_ends_with_the_last_column_and_row() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    buildable_map(c);
    let free = |c: &mut Ctx, centre| site_is_free(c, HOUSE as u32, centre) & 0xff;
    size(c, HOUSE, 5, 1);
    assert_eq!((free(c, 0x1002), free(c, 0x10fd), free(c, 0x10fe)), (1, 1, 0), "right");
    size(c, HOUSE, 1, 5);
    assert_eq!((free(c, 0x0210), free(c, 0xfd10), free(c, 0xfe10)), (1, 1, 0), "bottom");
}

#[test]
fn a_gate_goes_into_a_wall() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    wall_types(c);
    let free = |c: &mut Ctx, centre| site_is_free(c, GATE as u32, centre) & 0xff;
    for (i, t) in (1..).zip([0x1010, 0x1011, 0x1012, 0x1112, 0x1212]) {
        wall(c, i, AI, t);
    }
    // Between two pieces side by side or one above the other, but not at an end or a corner.
    let all = [0x1010, 0x1011, 0x1012, 0x1112, 0x1212, 0x1111];
    assert_eq!(all.map(|t| free(c, t)), [0, 1, 0, 1, 0, 0]);
    let taken = all.map(|t| site_taken_by_type(c, GATE as u32, t, AI as u32));
    assert_eq!(taken, [0x1010, 0xffff, 0x1012, 0xffff, 0x1212, 0x1111]);
    // Another gate is not a piece of wall.
    let class = c.rd8(crate::layout::map::TERRAIN_MARKERS.at(1));
    set_class(c, 0x1011, class, 0);
    assert_eq!((free(c, 0x1011), site_taken_by_type(c, GATE as u32, 0x1011, AI as u32)), (0, 0x1011));
}

#[test]
fn every_tile_of_a_large_gate_is_looked_at() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    wall_types(c);
    size(c, GATE, 3, 2);
    // A block of wall from 0x0f0e to 0x1012, a column wider than the gate on each side.
    let block = [0x0f0e_u16, 0x100e].into_iter().flat_map(|row| row..row + 5);
    for (i, t) in (1..).zip(block) {
        wall(c, i, AI, t);
    }
    assert_eq!(site_is_free(c, GATE as u32, 0x1010) & 0xff, 1);
    assert_eq!(site_taken_by_type(c, GATE as u32, 0x1010, 0), 0xffff);
    let (class, aux) = class(c, 0x1011);
    // The last tile of the gate, then the piece it would lean on.
    for (gone, taken) in [(0x1011, 0x1010), (0x1012, 0x1011)] {
        set_class(c, gone, 0, 0);
        assert_eq!(site_is_free(c, GATE as u32, 0x1010) & 0xff, 0, "without {gone:#x}");
        assert_eq!(site_taken_by_type(c, GATE as u32, 0x1010, 0), taken, "without {gone:#x}");
        set_class(c, gone, class, aux);
    }
}

#[test]
fn a_footprint_is_taken_by_the_buildings_of_others() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    size(c, HOUSE, 3, 2);
    let taken = |c: &mut Ctx, clan: u8| site_taken_by_type(c, HOUSE as u32, 0x1010, clan as u32);
    assert_eq!(taken(c, AI), 0xffff);
    // The footprint is 0x0f0f to 0x1011; the building's first tile is the last of it.
    let house = build(c, 5, OTHER, 8, 0x1011);
    stand(c, 5, 0x1011);
    assert_eq!((taken(c, AI), taken(c, OTHER)), (0x1011, 0xffff));
    house.set_owner(c, OWNER_UNDER_CONSTRUCTION);
    assert_eq!((taken(c, AI), taken(c, OTHER)), (0x1011, 0x1011));
    assert_eq!(taken(c, OWNER_UNDER_CONSTRUCTION), 0x1011, "whoever asks");
    build(c, 6, HUMAN, 8, 0x0e0e);
    stand(c, 6, 0x0e0e);
    assert_eq!(taken(c, AI), 0x0f0f, "the first one, row by row");
    c.wr16(TILE_OCCUPANT_PTR.get(c) + 0x0f0f * 2, 0);
    assert_eq!(taken(c, AI), 0x1011);
}

/// The only zone of the map, as inclusive columns and rows.
fn one_zone(ctx: &mut Ctx, x: (u16, u16), y: (u16, u16)) {
    for i in 0..Zone::COUNT {
        Zone::at(i).set_x1(ctx, 0xffff);
    }
    let z = Zone::at(3);
    z.set_x1(ctx, x.0);
    z.set_x2(ctx, x.1);
    z.set_y1(ctx, y.0);
    z.set_y2(ctx, y.1);
}

#[test]
fn a_free_tile_of_a_zone_is_looked_for_column_by_column() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    one_zone(c, (0x10, 0x11), (0x20, 0x21));
    // Two columns and one row to each side of (0x11, 0x21): (0x0f..=0x13, 0x20..=0x22).
    let find = |c: &mut Ctx| zone_free_tile(c, 0x2111, 2, 1);
    for (slot, t) in (1..).zip([0x2010, 0x2110, 0x2011, 0x2111]) {
        assert_eq!(find(c), t as u32);
        fighter(c, slot, HUMAN, 0, t);
    }
    assert_eq!(find(c), 0xffff);
    // Something else than a unit does not take a tile.
    c.wr16(TILE_OCCUPANT_PTR.get(c) + 0x2111 * 2, 0x8000);
    assert_eq!(find(c), 0x2111);
}

#[test]
fn a_free_tile_is_within_reach_and_on_the_map() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    one_zone(c, (0x12, 0x40), (0x20, 0x40));
    assert_eq!(zone_free_tile(c, 0x2010, 1, 9), 0xffff);
    assert_eq!(zone_free_tile(c, 0x2010, 2, 0), 0x2012);
    assert_eq!(zone_free_tile(c, 0x1e12, 0, 1), 0xffff);
    assert_eq!(zone_free_tile(c, 0x1e12, 0, 2), 0x2012);
    // A zone over the whole map: the columns and rows outside it are skipped.
    one_zone(c, (0, 0xff), (0, 0xff));
    assert_eq!(zone_free_tile(c, 0x0000, 1, 1), 0x0000);
    fighter(c, 1, HUMAN, 0, 0xffff);
    assert_eq!(zone_free_tile(c, 0xffff, 0, 1), 0xfeff);
    fighter(c, 2, HUMAN, 0, 0xfeff);
    assert_eq!(zone_free_tile(c, 0xffff, 0, 1), 0xffff);
}
