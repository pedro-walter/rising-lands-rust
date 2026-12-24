//! Tests of the footprint scans of [`super::area`] that need no game data.

use super::area::*;
use crate::layout::buildings::{Building, BuildingFootprint};
use crate::layout::map::*;
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

const CLASS: u32 = 0x60_0000;
const OCC: u32 = 0x61_0000;
const FLAGS: u32 = 0x62_0000;
const IMAGES: u32 = 0x63_0000;
const PLANE: u32 = 0x64_0000;

fn setup(ctx: &mut Ctx) {
    TILE_CLASS_PTR.set(ctx, CLASS);
    TILE_OCCUPANT_PTR.set(ctx, OCC);
    TILE_FLAGS_PTR.set(ctx, FLAGS);
    TILE_IMAGES_PTR.set(ctx, IMAGES);
    TERRAIN_MARKERS.set(ctx, 0, 0x40);
    TERRAIN_MARKERS.set(ctx, 1, 0x42);
}

fn footprint(ctx: &mut Ctx, kind: u8, w: u16, h: u16) {
    let f = BuildingFootprint::at(kind as u32);
    f.set_width(ctx, w);
    f.set_height(ctx, h);
}

fn building(ctx: &mut Ctx, id: u32, kind: u8, tile: u16) {
    Building::at(id).set_kind(ctx, kind);
    Building::at(id).set_tile(ctx, tile);
}

#[test]
fn terrain_run_raises_the_level_of_buildings_on_it() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // A row run on tiles 0x0201..=0x0205 (the class marks the neighbours the walk looks at).
    for t in 0x0200..=0x0206u32 {
        ctx.wr8(CLASS + t, 0x42);
    }
    building(&mut ctx, 1, 0, 0x0203);
    building(&mut ctx, 2, 0, 0x0204);
    building(&mut ctx, 3, 0, 0x0300);
    count_terrain_run(&mut ctx, 0x0203, 1);
    let level = |ctx: &Ctx, i| Building::at(i).level(ctx);
    assert_eq!((level(&ctx, 1), level(&ctx, 2), level(&ctx, 3)), (1, 1, 0));
    // A flagged tile on the run cancels the count.
    ctx.wr8(FLAGS + 0x0202, 1);
    count_terrain_run(&mut ctx, 0x0203, 1);
    assert_eq!(level(&ctx, 1), 1);
}

#[test]
fn terrain_run_along_a_column_walks_up_and_down() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    for t in [0x0105u32, 0x0205, 0x0305, 0x0405, 0x0505] {
        ctx.wr8(CLASS + t, 0x42);
    }
    building(&mut ctx, 1, 0, 0x0305);
    Building::at(1).set_field_7c(&mut ctx, 1);
    count_terrain_run(&mut ctx, 0x0305, 1);
    assert_eq!(Building::at(1).level(&ctx), 1);
    // A column 0 stops the walk up after one step.
    building(&mut ctx, 2, 0, 0x0300);
    Building::at(2).set_field_7c(&mut ctx, 1);
    for t in [0x0200u32, 0x0300, 0x0400] {
        ctx.wr8(CLASS + t, 0x42);
    }
    count_terrain_run(&mut ctx, 0x0300, 2);
    assert_eq!(Building::at(2).level(&ctx), 1);
}

#[test]
fn ring_and_footprint_planes() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    footprint(&mut ctx, 3, 2, 2);
    building(&mut ctx, 4, 3, 0x0505);
    PLANE_PTRS.set(&mut ctx, 1, PLANE);
    FOG_MAPS.set(&mut ctx, 0, PLANE);
    // Everything starts clear (revealed): the ring is revealed.
    assert_eq!(ring_revealed(&mut ctx, 4, 0, 0, 0, 0, 0) & 0xff, 1);
    assert_eq!(footprint_plane_clear(&mut ctx, 4, 1) & 0xff, 1);
    // Set bit 0x10 on every tile around: nothing is revealed; the counters come back.
    for row in 4..=7u32 {
        for col in 4..=7u32 {
            ctx.wr8(PLANE + row * 0x100 + col, 0x10);
        }
    }
    assert_eq!(ring_revealed(&mut ctx, 4, 0, 0, 0, 0, 0), 0);
    assert_eq!(footprint_plane_clear(&mut ctx, 4, 1), 0);
    // Only a footprint tile clear.
    ctx.wr8(PLANE + 0x0506, 0);
    assert_eq!(footprint_plane_clear(&mut ctx, 4, 1) & 0xff, 1);
    // A ring corner clear.
    ctx.wr8(PLANE + 0x0404, 0);
    assert_eq!(ring_revealed(&mut ctx, 4, 0, 0, 0, 0, 0) & 0xff, 1);
}

#[test]
fn view_score_by_distance() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    VIEW_X.set(&mut ctx, 10);
    VIEW_Y.set(&mut ctx, 10);
    VIEW_W.set(&mut ctx, 20);
    VIEW_H.set(&mut ctx, 20);
    building(&mut ctx, 1, 0, 0x1414);
    assert_eq!(view_distance_score(&mut ctx, 1), 0x100);
    building(&mut ctx, 1, 0, 0x1414 + 0x0f);
    assert_eq!(view_distance_score(&mut ctx, 1), 0xb4);
    building(&mut ctx, 1, 0, 0x1414 + 0x14);
    assert_eq!(view_distance_score(&mut ctx, 1), 0x64);
    building(&mut ctx, 1, 0, 0x1414 + 0x2800);
    assert_eq!(view_distance_score(&mut ctx, 1), 0);
}

#[test]
fn clearing_a_footprint_and_setting_images() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    footprint(&mut ctx, 5, 2, 2);
    building(&mut ctx, 1, 5, 0x0a05);
    for t in [0x0a05u32, 0x0a06, 0x0b05, 0x0b06, 0x0a07] {
        ctx.wr8(FLAGS + t, 3);
    }
    // Without any occupied cell (the sequence table is empty) nothing is cleared.
    clear_footprint(&mut ctx, 1, 1);
    assert_eq!(ctx.rd8(FLAGS + 0x0a05), 3);
    // With flag 0 the images are set: 0x15d + x % 8 + (y % 8) * 8, with x running on.
    clear_footprint(&mut ctx, 1, 0);
    assert_eq!(ctx.rd16(IMAGES + 0x0a05 * 2), 0x15d + 5 + 2 * 8);
    assert_eq!(ctx.rd16(IMAGES + 0x0a06 * 2), 0x15d + 6 + 2 * 8);
    assert_eq!(ctx.rd16(IMAGES + 0x0b05 * 2), 0x15d + 7 + 3 * 8);
    assert_eq!(ctx.rd16(IMAGES + 0x0b06 * 2), 0x15d + 3 * 8);
}

#[test]
fn neighbour_masks_are_stored_on_the_buildings_around() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // Tile 0x0505: its left neighbour is class 0x40 and holds building 3; the right one has
    // the class but no building; the one above has a building but not the class.
    ctx.wr8(CLASS + 0x0504, 0x40);
    ctx.wr16(OCC + 0x0504 * 2, 0x8000 | (3 << 5));
    ctx.wr8(CLASS + 0x0506, 0x40);
    ctx.wr16(OCC + 0x0405 * 2, 0x8000 | (4 << 5));
    ctx.wr8(CLASS + 0x0605, 0x40);
    ctx.wr16(OCC + 0x0605 * 2, 0x8000 | (5 << 5));
    Building::at(3).set_field_7c(&mut ctx, 0xffff);
    refresh_neighbour_masks(&mut ctx, 0x0505);
    assert_ne!(Building::at(3).field_7c(&ctx), 0xffff);
    assert!(Building::at(5).field_7c(&ctx) <= 0xf);
    assert_eq!(Building::at(4).field_7c(&ctx), 0);
}

#[test]
fn tile_search_around_the_corner_and_the_edge() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    footprint(&mut ctx, 3, 2, 2);
    building(&mut ctx, 1, 3, 0x0505);
    // Type 3: the corner tile; everything around it free: the first tile of the square.
    let corner = crate::buildings::corner_tile(&mut ctx, 1, 0, 0);
    let first = corner - 0x101;
    assert_eq!(free_tile_near_corner(&mut ctx, 1, 0, 0) & 0xffff, first);
    // The first tile flagged: the next one comes.
    ctx.wr8(FLAGS + first, 1);
    assert_eq!(free_tile_near_corner(&mut ctx, 1, 0, 0) & 0xffff, first + 1);
    // Everything flagged: the corner itself comes back.
    for t in first..=first + 0x202 {
        ctx.wr8(FLAGS + t, 1);
    }
    assert_eq!(free_tile_near_corner(&mut ctx, 1, 0, 0), corner);

    footprint(&mut ctx, 3, 4, 4);
    building(&mut ctx, 2, 3, 0x0808);
    let base = pick_clear_tile(&mut ctx, 2);
    assert_eq!(base, 0x0908);
    // Every tile of the square is clear: the last one wins.
    assert_eq!(Building::at(2).field_7c(&ctx), 0x0a09);
    for t in 0..0x1000 {
        ctx.wr8(FLAGS + t, 1);
    }
    pick_clear_tile(&mut ctx, 2);
    assert_eq!(Building::at(2).field_7c(&ctx), base as u16);
}

#[test]
fn occupied_centre_and_tile_sprite() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    footprint(&mut ctx, 7, 3, 3);
    building(&mut ctx, 2, 7, 0x0a0a);
    // Cells 4 and 5 (row 1, columns 1 and 2) are occupied: the centre is the tile plus one row and
    // one column.
    ctx.wr8(0x495d30 + 4, 1);
    ctx.wr8(0x495d30 + 5, 1);
    assert_eq!(occupied_centre(&mut ctx, 2), 0x0b0b);
    // The upper half of the register is that of the record offset.
    building(&mut ctx, 300, 7, 0x0a0a);
    assert_eq!(occupied_centre(&mut ctx, 300), ((300 * 0x114) & 0xffff_0000) | 0x0b0b);
    // Sprite index: kind 0xe and kind 8, other kinds.
    building(&mut ctx, 3, 0xe, 0x0102);
    assert_eq!(tile_sprite(&mut ctx, 3, 0), 0x0102 + 0x402);
    building(&mut ctx, 3, 0x20, 0x0102);
    assert_eq!(tile_sprite(&mut ctx, 3, 0), 0);
    building(&mut ctx, 3, 8, 0x0102);
    crate::layout::units::UNITS_PTR.set(&mut ctx, 0x65_0000);
    crate::layout::units::Unit::from_addr(0x65_0000).offset(1).set_kind(&mut ctx, 3);
    assert_eq!(tile_sprite(&mut ctx, 3, 1), 0x0102 + 0x403);
    crate::layout::units::Unit::from_addr(0x65_0000).offset(1).set_kind(&mut ctx, 0xc);
    assert_eq!(tile_sprite(&mut ctx, 3, 1), 0x0102 + 0x403);
    crate::layout::units::Unit::from_addr(0x65_0000).offset(1).set_kind(&mut ctx, 0x1);
    assert_eq!(tile_sprite(&mut ctx, 3, 1), 0x0102 + 0x303);
}

#[test]
fn footprint_neighbours_are_found_around_a_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    footprint(&mut ctx, 0, 2, 2);
    building(&mut ctx, 1, 0, 0x0505);
    // The sequence bytes of type 0 (all four footprint tiles count).
    for i in 0..4 {
        ctx.wr8(0x495c04 + i, 1);
    }
    assert_eq!(touches_footprint(&mut ctx, 1, 0x0407), 1);
    // 0x0506 is one row down, one column left; the stale frame words read as zero here.
    assert_eq!(footprint_neighbour(&mut ctx, 1, 0x0407) & 0xffff, 0x0506);
    assert_eq!(touches_footprint(&mut ctx, 1, 0x0909), 0);
    assert_eq!(footprint_neighbour(&mut ctx, 1, 0x0909), 0xffff);
    ctx.wr8(0x495c04 + 1, 0);
    // Without footprint index 1, the first match around 0x0506 is the tile to its left.
    assert_eq!(footprint_neighbour(&mut ctx, 1, 0x0506) & 0xffff, 0x0505);
}

#[test]
fn corner_block_needs_unflagged_tiles_and_a_sequence_byte() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    building(&mut ctx, 1, 0, 0x0505);
    assert_eq!(corner_block_free(&mut ctx, 1, 0x0303) & 0xff, 0);
    ctx.wr8(0x495c04 + 0x0303, 7);
    // AL 1, above it the bits the sequence routine keeps of its index.
    assert_eq!(corner_block_free(&mut ctx, 1, 0x0303), 0x301);
    ctx.wr8(FLAGS + 0x0202, 1);
    assert_eq!(corner_block_free(&mut ctx, 1, 0x0303), 0);
}
