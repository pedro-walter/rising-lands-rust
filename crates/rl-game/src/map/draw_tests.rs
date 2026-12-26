//! Tests of the drawn parts of [`super`]: the fog-shaded tile cache and the animated tiles of the
//! view.

use super::*;
use crate::layout::TICK_COUNTER;
use crate::layout::map::MAP_ENTRIES_PTR;
use crate::layout::sprites::SPRITE_TABLE;
use crate::layout::video::{SHAKE_INDEX, SHAKE_TABLE};
use crate::port::testing::FlatBackend;
use crate::units::test_world::world;

const TABLE: u32 = 0x66_0000;
const RECORDS: u32 = 0x67_0000;
const PIXELS: u32 = 0x70_0000;

/// A record for sprite `index` of size `w` by 1 with its own pixel block, whose bytes are `data`.
fn sprite(c: &mut Ctx, index: u32, w: u16, data: &[u8]) {
    let (rec, px) = (RECORDS + index * 0x10, PIXELS + index * 0x500);
    c.wr32(TABLE + (index - 1) * 4, rec);
    c.wr16(rec, w);
    c.wr16(rec + 2, 1);
    c.wr32(rec + 8, px);
    c.wr_bytes(px, data);
}

/// The source sprite 10 (all 1), the overlays `0x439 + k` (skip `k`, then one literal `0x80 + k`),
/// three cache sprites and a colour table that adds 1.
fn fog_setup(c: &mut Ctx) {
    SPRITE_TABLE.set(c, TABLE);
    RECORD_FIELD.set(c, TABLE);
    sprite(c, 10, 32, &[1; 0x420]);
    for k in 0..9u32 {
        sprite(c, 0x439 + k, k as u16 + 1, &[k as u8, 0xff, 0x80 + k as u8]);
    }
    for i in 0..3 {
        sprite(c, 0x442 + i, 32, &[0; 0x420]);
    }
    let remap = 0x68_0000;
    for v in 0..=255u8 {
        c.wr8(remap + v as u32, v.wrapping_add(1));
    }
    crate::layout::sprites::REMAP_A.set(c, remap);
    MAP_ENTRIES_PTR.set(c, 0x69_0000);
    MAP_ENTRY_COUNT.set(c, 3);
}

/// The edge nibble and the fog byte of tile 0x505 for the viewing clan.
fn fogged(c: &mut Ctx, edge: u8, fog: u8) {
    c.wr8(PLANE_PTRS.get(c, 0) + 0x505, edge);
    c.wr8(FOG_MAPS.get(c, 0) + 0x505, fog);
}

/// The first 16 pixels of cache sprite `index`.
fn cached(c: &Ctx, index: u32) -> [u8; 16] {
    let px = PIXELS + index * 0x500;
    std::array::from_fn(|i| c.rd8(px + i as u32))
}

/// A copy of sprite 10 with a fog mark at `fog` (+1) and an edge mark at `edge` (`0x80 + edge`).
fn shaded(fog: Option<usize>, edge: Option<usize>) -> [u8; 16] {
    let mut p = [1u8; 16];
    if let Some(k) = fog {
        p[1 + k] = 2;
    }
    if let Some(k) = edge {
        p[1 + k] = 0x80 + k as u8;
    }
    p
}

#[test]
fn a_hidden_or_clear_tile_uses_no_cache() {
    let mut b = world();
    let c = &mut b.ctx();
    fog_setup(c);
    fogged(c, 0x10, 0);
    assert_eq!(fog_tile_sprite(c, 10, 0x505), 0x439);
    fogged(c, 0, 0);
    assert_eq!(fog_tile_sprite(c, 0xabcd_000a, 0x505), 0xabcd_000a);
    assert_eq!(MAP_ENTRY_NEXT.get(c), 0);
}

#[test]
fn a_new_fog_sprite_is_the_tile_with_its_overlays_and_is_cached() {
    let mut b = world();
    let c = &mut b.ctx();
    fog_setup(c);
    // Edge 1 (overlay 4) on a revealed tile with fog nibble 2 (overlay 3).
    fogged(c, 1, 2);
    assert_eq!(fog_tile_sprite(c, 0x0003_000a, 0x505), 0x0003_0442);
    assert_eq!(cached(c, 0x442), shaded(Some(3), Some(4)));
    assert_eq!(MAP_ENTRY_NEXT.get(c), 1);
    assert_eq!(fog_tile_sprite(c, 0x0003_000a, 0x505), 0x442, "a cache hit keeps no upper half");
    // Unrevealed tiles take the full fog (nibble f: overlay 0).
    fogged(c, 0, 0x10);
    assert_eq!(fog_tile_sprite(c, 10, 0x505), 0x443);
    assert_eq!(cached(c, 0x443), shaded(Some(0), None));
    // An edge on a clear tile; the third entry is used and the ring goes round.
    fogged(c, 3, 0);
    assert_eq!(fog_tile_sprite(c, 10, 0x505), 0x444);
    assert_eq!(cached(c, 0x444), shaded(None, Some(7)));
    assert_eq!(MAP_ENTRY_NEXT.get(c), 0);
    fogged(c, 4, 0);
    assert_eq!(fog_tile_sprite(c, 10, 0x505), 0x442);
    assert_eq!(cached(c, 0x442), shaded(None, Some(2)));
}

#[test]
fn every_edge_and_fog_value_picks_its_overlay() {
    let offsets: [(u8, usize); 15] = [
        (1, 4),
        (2, 3),
        (3, 7),
        (4, 2),
        (5, 0),
        (6, 6),
        (7, 0),
        (8, 1),
        (9, 8),
        (0xa, 0),
        (0xb, 0),
        (0xc, 5),
        (0xd, 0),
        (0xe, 0),
        (0xf, 0),
    ];
    for (v, k) in offsets {
        let mut b = world();
        let c = &mut b.ctx();
        fog_setup(c);
        fogged(c, v, 0);
        fog_tile_sprite(c, 10, 0x505);
        assert_eq!(cached(c, 0x442), shaded(None, Some(k)), "edge {v:#x}");
    }
}

/// A 2 by 2 view of images from (`x`, `y`), with a shake table of zeros and an odd tick.
fn anim() -> FlatBackend {
    let mut b = world();
    let c = &mut b.ctx();
    VIEW_W.set(c, 2);
    VIEW_H.set(c, 2);
    b
}

fn image(c: &Ctx, t: u32) -> u16 {
    c.rd16(TILE_IMAGES_PTR.get(c) + t * 2)
}

fn set_image(c: &mut Ctx, t: u32, v: u16) {
    let a = TILE_IMAGES_PTR.get(c) + t * 2;
    c.wr16(a, v);
}

/// The tiles of the view at (5, 5), and one outside it on each side.
const VIEW: [u32; 4] = [0x505, 0x506, 0x605, 0x606];
const OUTSIDE: [u32; 4] = [0x504, 0x507, 0x405, 0x705];

#[test]
fn still_images_start_moving_when_the_shake_allows() {
    let mut b = anim();
    let c = &mut b.ctx();
    for t in VIEW.into_iter().chain(OUTSIDE) {
        set_image(c, t, 0x5d);
    }
    set_image(c, 0x506, 0x94);
    SHAKE_TABLE.set(c, 1, 1);
    SHAKE_TABLE.set(c, 3, 0x40);
    animate_view_tiles(c, 5, 5);
    assert_eq!(VIEW.map(|t| image(c, t)), [0x95, 0x94, 0x95, 0x95]);
    assert_eq!(OUTSIDE.map(|t| image(c, t)), [0x5d; 4]);
    assert_eq!(SHAKE_INDEX.get(c), 4);
}

#[test]
fn moving_images_step_on_even_ticks_and_fall_back_at_the_end() {
    let mut b = anim();
    let c = &mut b.ctx();
    for (t, v) in VIEW.into_iter().zip([0x95, 0x9c, 0x9c, 0x99]) {
        set_image(c, t, v);
    }
    TICK_COUNTER.set(c, 2);
    SHAKE_TABLE.set(c, 1, 1);
    animate_view_tiles(c, 5, 5);
    assert_eq!(VIEW.map(|t| image(c, t)), [0x96, 0x5d, 0x94, 0x9a]);
    TICK_COUNTER.set(c, 3);
    set_image(c, 0x505, 0x95);
    animate_view_tiles(c, 5, 5);
    assert_eq!(image(c, 0x505), 0x95, "odd ticks leave them");
}

#[test]
fn water_edges_step_by_four() {
    let mut b = anim();
    let c = &mut b.ctx();
    for (t, v) in VIEW.into_iter().zip([0x251, 0x252, 0x255, 0x256]) {
        set_image(c, t, v);
    }
    let aux = TILE_AUX_PTR.get(c);
    c.wr8(aux + 0x505, 1);
    animate_view_tiles(c, 5, 5);
    assert_eq!(VIEW.map(|t| image(c, t)), [0x255, 0x252, 0x251, 0x252]);
}

#[test]
fn a_rare_draw_marks_a_plant_tile() {
    let mut b = anim();
    let c = &mut b.ctx();
    crate::crt::stdio::tests::runtime(c);
    VIEW_W.set(c, 1);
    VIEW_H.set(c, 1);
    let seed = crate::crt::stdio::err_record_field(c);
    for (img, class, marked) in
        [(0x8b, 0, true), (0x92, 0, true), (0x6d, 0, true), (0x8a, 0, false), (0x93, 0, false), (0x8b, 3, false)]
    {
        set_image(c, 0x505, img);
        let a = TILE_CLASS_PTR.get(c) + 0x505;
        c.wr8(a, class);
        c.wr32(seed, 0);
        animate_view_tiles(c, 5, 5);
        let want = if marked { 0x1b } else { class };
        assert_eq!(c.rd8(a), want, "image {img:#x} class {class}");
    }
    // A seed whose draw is not a multiple of 0x400 marks nothing.
    c.wr8(TILE_CLASS_PTR.get(c) + 0x505, 0);
    set_image(c, 0x505, 0x8b);
    c.wr32(seed, 1);
    animate_view_tiles(c, 5, 5);
    assert_eq!(c.rd8(TILE_CLASS_PTR.get(c) + 0x505), 0);
}

/// Fix C51: what 200 ticks make of a map with water and mud everywhere, looked at from (`x`, `y`) by a peer
/// whose drawing has used up `drawn` entries of the shake table.
fn animated_on_a_peer(x: u16, y: u16, drawn: u8) -> (Vec<u16>, Vec<u8>, Vec<u8>) {
    let mut b = anim();
    b.rules = crate::rules::Profile::Fixed.into();
    let c = &mut b.ctx();
    VIEW_X.set(c, x);
    VIEW_Y.set(c, y);
    for i in 0..0x100 {
        SHAKE_TABLE.set(c, i, i as u8);
    }
    SHAKE_INDEX.set(c, drawn);
    let (class, aux) = (TILE_CLASS_PTR.get(c), TILE_AUX_PTR.get(c));
    for t in 0..0x1_0000u32 {
        set_image(c, t, if t & 1 == 0 { 0x5d } else { 0x6d });
        c.wr8(class + t, if t & 7 == 0 { 1 } else { 0 });
        c.wr8(aux + t, 0);
    }
    for tick in 0..200 {
        TICK_COUNTER.set(c, tick);
        animate_all_tiles(c);
        tiles::age_all_tiles(c);
    }
    assert_eq!(SHAKE_INDEX.get(c), drawn, "the shake table is the drawing's");
    let images = (0..0x1_0000).map(|t| image(c, t)).collect();
    let bytes = |at: u32| (0..0x1_0000).map(|t| c.rd8(at + t)).collect();
    (images, bytes(class), bytes(aux))
}

#[test]
fn in_a_network_game_the_tiles_move_alike_wherever_a_peer_looks() {
    let (images, class, aux) = animated_on_a_peer(5, 5, 0);
    assert!((images.clone(), class.clone(), aux.clone()) == animated_on_a_peer(200, 90, 77));
    // As often as in the original: 1 in 64 ticks a still water tile begins its 16 ticks, 1 in 1024 a mud
    // tile bubbles for 32, 1 in 4 of the 50 fourth ticks a tree moves on.
    let share = |n: usize, of: usize| n * 1000 / of;
    let water = images.iter().step_by(2).filter(|i| (0x95..=0x9c).contains(*i)).count();
    assert!((150..=250).contains(&share(water, 0x8000)), "{water}");
    let mud = class.iter().skip(1).step_by(2).filter(|c| **c == 0x1b).count();
    assert!((20..=45).contains(&share(mud, 0x8000)), "{mud}");
    for frame in 0..4 {
        let trees = aux.iter().step_by(8).filter(|a| **a == frame).count();
        assert!((200..=300).contains(&share(trees, 0x2000)), "{frame}: {trees}");
    }
}
