//! Tests of the fog edges and watchers ([`super::fog`]) and of the footprint table
//! ([`super::footprint`]).

use super::fog::*;
use super::footprint::*;
use crate::ai::saveload_tests::{play, words};
use crate::layout::map::*;
use crate::minimap::{BUF_LAYER_B, BUF_SHOWN};
use crate::port::{Ctx, Mem};
use crate::units::test_world::world;

/// Clears the plane at `base` to `v`.
fn fill(ctx: &mut Ctx, base: u32, v: u8) {
    for i in 0..0x4000 {
        ctx.wr8(base + i, v);
    }
}

/// The bytes of `plane` around tile `t`: left, above, own, right, below.
fn around(ctx: &Ctx, plane: u32, t: u32) -> [u8; 5] {
    [t - 1, t - 0x100, t, t + 1, t + 0x100].map(|i| ctx.rd8(plane + i))
}

#[test]
fn clearing_edges_takes_the_neighbours_shared_bits_and_the_own_one() {
    let mut b = world();
    let c = &mut b.ctx();
    let plane = PLANE_PTRS.get(c, 1);
    fill(c, plane, 0x1f);
    clear_edges(c, 0x1010, 1);
    assert_eq!(around(c, plane, 0x1010), [0x1d, 0x1e, 0x0f, 0x17, 0x1b]);
}

#[test]
fn a_tile_on_the_map_edge_loses_its_own_edge_bits() {
    let mut b = world();
    let c = &mut b.ctx();
    let plane = PLANE_PTRS.get(c, 1);
    fill(c, plane, 0x1f);
    clear_edges(c, 0, 1);
    assert_eq!(c.rd8(plane), 0x0f & !0x0c, "left and top edges, and bit 0x10");
    assert_eq!((c.rd8(plane + 1), c.rd8(plane + 0x100)), (0x17, 0x1b));
    fill(c, plane, 0x1f);
    clear_edges(c, 63 | 63 << 8, 1);
    assert_eq!(c.rd8(plane + (63 | 63 << 8)), 0x0c, "right and bottom edges");
    assert_eq!((c.rd8(plane + (62 | 63 << 8)), c.rd8(plane + (63 | 62 << 8))), (0x1d, 0x1e));
}

/// The mini-map's shown pixel of tile `t`.
fn shown(ctx: &Ctx, t: u16) -> u8 {
    let idx = (t >> 8) as u32 * 64 + (t & 0xff) as u32;
    ctx.rd8(ctx.rd32(BUF_SHOWN) + idx)
}

/// Terrain value 7 for image 0, and a remap table that adds 0x40.
fn minimap_colours(ctx: &mut Ctx) {
    TERRAIN_IMAGE_VALUE.set(ctx, 0, 7);
    let remap = 0x64_0000 + 0x8000;
    for v in 0..=255u8 {
        ctx.wr8(remap + v as u32, v.wrapping_add(0x40));
    }
    crate::layout::sprites::REMAP_A.set(ctx, remap);
}

#[test]
fn a_tile_with_edges_left_is_painted_on_the_mini_map() {
    let mut b = world();
    let c = &mut b.ctx();
    minimap_colours(c);
    let plane = PLANE_PTRS.get(c, 0);
    clear_edges(c, 0x1010, 0);
    assert_eq!(shown(c, 0x1010), 0, "an empty byte");
    c.wr8(plane + 0x1010, 0x11);
    clear_edges(c, 0x1010, 0);
    assert_eq!((c.rd8(plane + 0x1010), shown(c, 0x1010)), (1, 0x47));
}

/// The fog map and watcher count of clan 0.
fn fog_and_count(ctx: &Ctx, t: u16) -> (u8, u8) {
    (ctx.rd8(FOG_MAPS.get(ctx, 0) + t as u32), ctx.rd8(FOG_COUNTS.get(ctx, 0) + t as u32))
}

#[test]
fn the_first_watcher_reveals_and_the_last_one_fogs() {
    let mut b = world();
    let c = &mut b.ctx();
    minimap_colours(c);
    let fog = FOG_MAPS.get(c, 0);
    fill(c, fog, 0x1f);
    let layer = c.rd32(BUF_LAYER_B);
    c.wr8(layer + 16 * 64 + 16, 0x33);
    watch(c, 0x1010, 0);
    assert_eq!(fog_and_count(c, 0x1010), (0x0f, 1));
    assert_eq!((c.rd8(fog + 0x100f), shown(c, 0x1010)), (0x1d, 0x33));
    c.wr8(fog + 0x1010, 0x1f);
    watch(c, 0x1010, 0);
    assert_eq!(fog_and_count(c, 0x1010), (0x1f, 2), "a watched tile is not cleared again");
    unwatch(c, 0x1010, 0);
    assert_eq!(fog_and_count(c, 0x1010), (0x1f, 1), "two watchers");
    fill(c, fog, 0);
    let remap_shown = c.rd32(BUF_SHOWN) + 16 * 64 + 16;
    c.wr8(remap_shown, 0);
    unwatch(c, 0x1010, 0);
    assert_eq!(fog_and_count(c, 0x1010), (0x10, 0));
    assert_eq!((c.rd8(fog + 0x100f), c.rd8(fog + 0x0f10), c.rd8(fog + 0x1011), c.rd8(fog + 0x1110)), (2, 1, 8, 4));
    assert_eq!(shown(c, 0x1010), 0x47);
    unwatch(c, 0x1010, 0);
    assert_eq!(fog_and_count(c, 0x1010), (0x10, 0), "no watcher to take off");
}

#[test]
fn counts_stop_at_0xff_and_clans_4_and_200_keep_none() {
    let mut b = world();
    let c = &mut b.ctx();
    let counts = FOG_COUNTS.get(c, 0);
    c.wr8(counts + 0x505, 0xff);
    watch(c, 0x505, 0);
    assert_eq!(c.rd8(counts + 0x505), 0xff);
    for clan in [4u8, 200] {
        let counts = 0x64_0000 + 0x9000 + clan as u32 * 0x100;
        c.wr32(FOG_COUNTS.at(clan as u32), counts);
        c.wr32(FOG_MAPS.at(clan as u32), PLANE_PTRS.get(c, 3));
        watch(c, 0x505, clan);
        assert_eq!(c.rd8(counts + 0x505), 0, "clan {clan}");
        c.wr8(counts + 0x505, 1);
        unwatch(c, 0x505, clan);
        assert_eq!(c.rd8(counts + 0x505), 1, "clan {clan}");
    }
}

/// Footprint entries `(anchor, value)` 0 to 2, and the table of tile images at the map's.
fn footprints(ctx: &mut Ctx, entries: &[(u16, u16)]) {
    for (i, &(anchor, value)) in (0..).zip(entries) {
        Footprint::at(i).set_anchor(ctx, anchor);
        Footprint::at(i).set_value(ctx, value);
    }
}

fn aux(ctx: &Ctx, t: u16) -> u8 {
    ctx.rd8(TILE_AUX_PTR.get(ctx) + t as u32)
}

#[test]
fn the_aux_bytes_of_a_footprint_go_up_and_down() {
    let mut b = world();
    let c = &mut b.ctx();
    footprints(c, &[(0x0505, 3)]);
    aux_up(c, 0x0606);
    assert_eq!([0x505, 0x506, 0x507, 0x605].map(|t| aux(c, t)), [1, 1, 0, 0]);
    aux_up(c, 0x0505);
    aux_down(c, 0x0506);
    assert_eq!((aux(c, 0x505), aux(c, 0x506)), (1, 1));
    aux_down(c, 0x0505);
    aux_down(c, 0x0505);
    assert_eq!(aux(c, 0x505), 0xff, "the byte wraps");
    // No entry matches.
    aux_up(c, 0x1010);
    assert_eq!(aux(c, 0x1010), 0);
}

#[test]
fn a_footprint_wears_down_and_turns_into_its_ruin() {
    let mut b = world();
    let c = &mut b.ctx();
    footprints(c, &[(0x0505, 2), (0x0808, 0)]);
    let image = |c: &Ctx, t: u32| c.rd16(TILE_IMAGES_PTR.get(c) + t * 2);
    assert_eq!(wear_down(c, 0x0505, 0xabcd_1234), 1);
    assert_eq!((Footprint::at(0).value(c), image(c, 0x505)), (1, 0));
    assert_eq!(wear_down(c, 0x0506, 0xabcd_1234), 0xabcd_0001);
    assert_eq!(Footprint::at(0).value(c), 0);
    assert_eq!((image(c, 0x505), image(c, 0x506)), (0x1db, 0x1dc));
    assert_eq!(wear_down(c, 0x0808, 0xabcd_1234), 0xabcd_0000);
    assert_eq!(image(c, 0x808), 0x1db);
    assert_eq!(wear_down(c, 0x1010, 0xabcd_1234), 0);
}

#[test]
fn the_footprint_table_is_read_and_the_rest_of_it_cleared() {
    let mut b = world();
    let c = &mut b.ctx();
    for i in 0..21 {
        Footprint::at(i).set_anchor(c, 0x7777);
    }
    let mut bytes = words(&[2]);
    bytes.extend(words(&[0x0102, 5, 0x0304, 6]));
    play(c, &bytes, load);
    let read = |c: &Ctx, i| (Footprint::at(i).anchor(c), Footprint::at(i).value(c));
    assert_eq!((read(c, 0), read(c, 1)), ((0x0102, 5), (0x0304, 6)));
    assert_eq!([2, 19, 20].map(|i| Footprint::at(i).anchor(c)), [0, 0, 0x7777]);
}
