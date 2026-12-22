use super::tiles::*;
use crate::layout::map::*;
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

fn setup(ctx: &mut Ctx) {
    MAP_WIDTH.set(ctx, 10);
    MAP_HEIGHT.set(ctx, 8);
    TILE_CLASS_PTR.set(ctx, 0x60_0000);
}

#[test]
fn directions_and_steps_agree() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let from = 0x0304u32;
    for dir in [1u8, 3, 5, 7, 9, 0xb, 0xd, 0xf] {
        let to = step(&mut ctx, from, dir);
        assert_eq!(direction(&mut ctx, from as u16, to as u16), dir);
    }
    assert_eq!(step(&mut ctx, 0x0300, 1), 0xffff, "left edge");
    assert_eq!(step(&mut ctx, 0x0009, 9), 0xffff, "right edge");
    assert_eq!(step(&mut ctx, 0x0704, 0xd), 0xffff, "bottom edge");
    assert_eq!(step(&mut ctx, 0x0304, 2), 0x0304, "not a direction");
}

#[test]
fn search_finds_the_nearest_ring() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    ctx.wr8(0x60_0000 + 0x0506, 0x20);
    assert_eq!(find_class_near(&mut ctx, 0x0304, 1, 0x1e, 0x35), 0xffff, "the match is in ring 2");
    assert_eq!(find_class_near(&mut ctx, 0x0304, 2, 0x1e, 0x35), 0x0506);
    assert_eq!(find_class_near(&mut ctx, 0x0506, 0, 0x1e, 0x35), 0x0506, "the tile itself");
}

#[test]
fn marker_aging_clears_at_the_limit() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    TILE_AUX_PTR.set(&mut ctx, 0x61_0000);
    crate::layout::TICK_COUNTER.set(&mut ctx, 0);
    ctx.wr8(0x60_0000 + 7, 0x3e);
    ctx.wr8(0x61_0000 + 7, 0x1f);
    age_view_tiles(&mut ctx, 7, 0);
    assert_eq!((ctx.rd8(0x60_0000 + 7), ctx.rd8(0x61_0000 + 7)), (0x3e, 0x1f), "view is empty: nothing happens");
    crate::layout::map::VIEW_W.set(&mut ctx, 1);
    crate::layout::map::VIEW_H.set(&mut ctx, 1);
    age_view_tiles(&mut ctx, 7, 0);
    assert_eq!((ctx.rd8(0x60_0000 + 7), ctx.rd8(0x61_0000 + 7)), (0, 0), "aux reached 0x20");
}

#[test]
fn free_tile_search_keeps_a_usable_tile_and_fails_in_a_blocked_neighbourhood() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    TILE_AUX_PTR.set(&mut ctx, 0x61_0000);
    assert_eq!(find_tile_for_class(&mut ctx, 0x0505, 3), 0x0505, "empty tile is usable");
    for dy in 0..=10u32 {
        for dx in 0..=10u32 {
            ctx.wr8(0x60_0000 + ((dy << 8) | dx), 9);
        }
    }
    assert_eq!(tile_takes_class(&mut ctx, 0x0505, 3), 0);
    assert_eq!(find_tile_for_class(&mut ctx, 0x0505, 3), 0xffff, "all neighbours hold another class");
    ctx.wr8(0x60_0000 + 0x0505, 3);
    ctx.wr8(0x61_0000 + 0x0505, 0x1f);
    assert_eq!(tile_takes_class(&mut ctx, 0x0505, 3), 0, "aux 0x1f blocks the same class");
}

const CLASS: u32 = 0x60_0000;
const AUX: u32 = 0x61_0000;
const FLAGS: u32 = 0x62_0000;
const IMAGES: u32 = 0x63_0000;

fn full_setup(ctx: &mut Ctx) {
    setup(ctx);
    TILE_AUX_PTR.set(ctx, AUX);
    TILE_FLAGS_PTR.set(ctx, FLAGS);
    TILE_IMAGES_PTR.set(ctx, IMAGES);
}

#[test]
fn class_and_image_tests_return_the_documented_registers() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    full_setup(&mut ctx);
    let t = 0x0207u32;
    ctx.wr8(CLASS + t, 0x43);
    assert_eq!(tile_marker_index(&mut ctx, t as u16), 1);
    assert_eq!(tile_marker_index_reg(&mut ctx, t as u16) & !0xff, (CLASS + t) & !0xff);
    ctx.wr8(CLASS + t, 0x10);
    assert_eq!(tile_marker_index(&mut ctx, t as u16), 0xff);
    assert_eq!(tile_class_is_42_to_44(&mut ctx, t as u16), 0);
    ctx.wr8(CLASS + t, 0x44);
    assert_eq!(tile_class_is_42_to_44(&mut ctx, t as u16), 1);
    assert_eq!(tile_is_class_42_or_36(&mut ctx, t as u16), 0);
    ctx.wr8(CLASS + t, 0x36);
    assert_eq!(tile_is_class_42_or_36(&mut ctx, t as u16), 1);
    assert_eq!(tile_class_is_1d_to_34(&mut ctx, t as u16), 0);
    ctx.wr8(CLASS + t, 0x20);
    assert_eq!(tile_class_is_1d_to_34(&mut ctx, t as u16), 1);
    ctx.wr8(CLASS + t, 0x46);
    ctx.wr8(AUX + t, 5);
    assert_eq!(tile_class_46_with_aux(&mut ctx, t, 5), 0x0201);
    assert_eq!(tile_class_46_with_aux(&mut ctx, t, 6), 0x0200);

    // images
    ctx.wr16(IMAGES + t * 2, 0x252);
    assert_eq!(tile_image_is_251_or_255(&mut ctx, 0xabcd_0207), 0xabcd_0201);
    ctx.wr16(IMAGES + t * 2, 0x255);
    assert_eq!(tile_image_is_251_or_255(&mut ctx, t), 0x0201);
    ctx.wr16(IMAGES + t * 2, 0x300);
    assert_eq!(tile_image_is_251_or_255(&mut ctx, t), 0x0300);
    ctx.wr16(IMAGES + t * 2, 0x160);
    assert_eq!(tile_image_is_15d_to_1a4(&mut ctx, t), 0x0201);
    ctx.wr16(IMAGES + t * 2, 0x1a4);
    assert_eq!(tile_image_is_15d_to_1a4(&mut ctx, t), 0x0101);
    ctx.wr16(IMAGES + t * 2, 0x1a5);
    assert_eq!(tile_image_is_15d_to_1a4(&mut ctx, t), 0x0100);
    ctx.wr16(IMAGES + t * 2, 0x1dd);
    assert_eq!(tile_image_is_1dd_to_25f(&mut ctx, t), 0x0101);
    ctx.wr16(IMAGES + t * 2, 0x260);
    assert_eq!(tile_image_is_1dd_to_25f(&mut ctx, t), 0x0200);

    // terrain value
    ctx.wr8(CLASS + t, 0x20);
    assert_eq!(tile_terrain_value(&mut ctx, 0x1111_0207), 0x1111_021e);
    ctx.wr8(CLASS + t, 0);
    ctx.wr16(IMAGES + t * 2, 0x2be);
    assert_eq!(tile_terrain_value(&mut ctx, t), 0x021e);
    ctx.wr16(IMAGES + t * 2, 0x10);
    ctx.wr8(TERRAIN_IMAGE_VALUE.at(0x10), 7);
    assert_eq!(tile_terrain_value(&mut ctx, t), 7);
}

#[test]
fn flags_planes_and_counters() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    full_setup(&mut ctx);
    let t = 0x0309u32;
    tile_flags_set(&mut ctx, t as u16, 0x05);
    assert_eq!(tile_flags_any(&mut ctx, t, 0x04), 1);
    assert_eq!(tile_flags_any(&mut ctx, t, 0x02), 0);
    tile_flags_clear(&mut ctx, t, 0x01);
    assert_eq!(ctx.rd8(FLAGS + t), 0x04);
    tile_set_image(&mut ctx, t, 0x1234);
    assert_eq!(ctx.rd16(IMAGES + t * 2), 0x1234);

    PLANE_PTRS.set(&mut ctx, 1, 0x64_0000);
    FOG_MAPS.set(&mut ctx, 2, 0x65_0000);
    ctx.wr8(0x64_0000 + t, 0x10);
    assert_eq!(plane_bit10_clear(&mut ctx, t, 1), 0x0300);
    assert_eq!(plane_low5_clear(&mut ctx, t, 1), 0x0300);
    ctx.wr8(0x64_0000 + t, 0x20);
    assert_eq!(plane_bit10_clear(&mut ctx, t, 1), 0x0301);
    assert_eq!(plane_low5_clear(&mut ctx, t, 1), 0x0301);
    assert_eq!(fog_revealed(&mut ctx, t, 2), 0x0301);
    ctx.wr8(0x65_0000 + t, 0x01);
    assert_eq!(fog_low5_clear(&mut ctx, t, 2), 0x0300);

    ctx.wr8(CLASS + t, 0x44);
    ctx.wr8(AUX + t, 2);
    assert_eq!(tile_marker_count_down(&mut ctx, t), 0x0302);
    assert_eq!((ctx.rd8(CLASS + t), ctx.rd8(AUX + t)), (0x44, 1));
    assert_eq!(tile_marker_count_down(&mut ctx, t), 0x0302);
    assert_eq!((ctx.rd8(CLASS + t), ctx.rd8(AUX + t)), (0, 0));
    assert_eq!(tile_marker_count_down(&mut ctx, t), 0x0300);

    ctx.wr8(CLASS + t, 0x30);
    tile_class_wear(&mut ctx, t as u16);
    assert_eq!(ctx.rd8(CLASS + t), 0);
    ctx.wr8(CLASS + t, 0x34);
    tile_class_wear(&mut ctx, t as u16);
    assert_eq!(ctx.rd8(CLASS + t), 0x2a);
    ctx.wr8(CLASS + t, 0x50);
    tile_class_wear(&mut ctx, t as u16);
    assert_eq!(ctx.rd8(CLASS + t), 0x50);
}

#[test]
fn takes_class_and_diagonal_directions() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    full_setup(&mut ctx);
    assert_eq!(tile_takes_class(&mut ctx, 0x0402, 3), 0x0401);
    ctx.wr8(CLASS + 0x0402, 3);
    assert_eq!(tile_takes_class(&mut ctx, 0x0402, 3), 1);
    ctx.wr8(CLASS + 0x0402, 5);
    assert_eq!(tile_takes_class(&mut ctx, 0x0402, 3), 0);
    for (a, b2, d) in [
        (0x0505u16, 0x0606u16, 0xbu8),
        (0x0505, 0x0404, 3),
        (0x0505, 0x0506, 9),
        (0x0505, 0x0405, 5),
        (0x0505, 0x0605, 0xd),
        (0x0505, 0x0504, 1),
        (0x0505, 0x0604, 0xf),
        (0x0505, 0x0406, 7),
    ] {
        assert_eq!(direction(&mut ctx, a, b2), d);
        assert_eq!(step(&mut ctx, a as u32, d), b2 as u32);
    }
    assert_eq!(direction(&mut ctx, 0x0505, 0x0505), 0);
    assert_eq!(step(&mut ctx, 0x0000, 3), 0xffff);
    assert_eq!(step(&mut ctx, 0x0001, 5), 0xffff, "going up from y=0 is off the map");
}

#[test]
fn aging_covers_each_marker_family() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    full_setup(&mut ctx);
    crate::layout::TICK_COUNTER.set(&mut ctx, 0);
    // (class, aux before, class after, aux after)
    let cases = [
        (0x18u8, 0x0fu8, 0x18u8, 0u8), // 0x17..0x1a: aux + 1 & 0xf
        (0x1b, 0x0f, 0, 0),            // cleared at 0x10
        (0x37, 0x03, 0x37, 0x04),
        (0x3b, 0x3f, 0, 0),       // 0x3b and 0x38 vanish
        (0x3c, 0x3f, 0x3b, 0),    // others drop one class
        (0x40, 0x1f, 0, 0),       // 0x3e..0x41 end at 0x20
        (0x42, 0x05, 0x42, 0x05), // above 0x41: untouched
        (0x10, 0x05, 0x10, 0x05), // 0xc..0x16: untouched
    ];
    for (i, (c, a, c2, a2)) in cases.into_iter().enumerate() {
        let t = 0x0100 + i as u32;
        ctx.wr8(CLASS + t, c);
        ctx.wr8(AUX + t, a);
        age_tile_for_test(&mut ctx, t as u16);
        assert_eq!((ctx.rd8(CLASS + t), ctx.rd8(AUX + t)), (c2, a2), "class {c:#x}");
    }
    // classes 1..=0xb advance only when the shake table allows it
    ctx.wr8(CLASS + 0x0200, 3);
    ctx.wr8(AUX + 0x0200, 3);
    crate::layout::video::SHAKE_INDEX.set(&mut ctx, 0);
    age_all_tiles(&mut ctx);
    assert_eq!(ctx.rd8(AUX + 0x0200), 0, "(3 + 1) & 3");
    assert_eq!(crate::layout::video::SHAKE_INDEX.get(&ctx), 1);
}

fn age_tile_for_test(ctx: &mut Ctx, t: u16) {
    VIEW_W.set(ctx, 1);
    VIEW_H.set(ctx, 1);
    age_view_tiles(ctx, (t & 0xff) as u32, (t >> 8) as u32);
}

#[test]
fn markers_spawn_next_to_free_ground_and_rings_find_tiles() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    full_setup(&mut ctx);
    let t = 0x0505u32;
    // no ground image anywhere: nothing spawns
    spawn_marker_next_to(&mut ctx, t);
    assert_eq!(ctx.rd8(CLASS + t - 1), 0);
    for n in [t - 1, t + 1, t - 0x100, t + 0x100] {
        ctx.wr16(IMAGES + n * 2, 0x9d);
    }
    ctx.wr8(CLASS + t - 1, 0x1d); // the left tile is taken: the right one gets the marker
    spawn_marker_next_to(&mut ctx, t);
    let c = ctx.rd8(CLASS + t + 1);
    assert!(c == 0x1d || c == 0x29);
    ctx.wr8(FLAGS + t + 0x100, 1);
    ctx.wr8(CLASS + t + 1, 0x1d);
    ctx.wr8(CLASS + t - 0x100, 0x1d);
    spawn_marker_next_to(&mut ctx, t);
    assert_eq!(ctx.rd8(CLASS + t + 0x100), 0, "flag bit 0 blocks the tile below");

    // the search for a tile that takes class 9: the origin and its eight neighbours are taken
    for dy in 4..=6u32 {
        for dx in 4..=6u32 {
            ctx.wr8(CLASS + ((dy << 8) | dx), 7);
        }
    }
    let found = find_tile_for_class(&mut ctx, 0x0505, 9);
    assert_ne!(found, 0xffff);
    assert_ne!(found, 0x0505);
    assert_eq!(ctx.rd8(CLASS + found), 0);
    // a class search in rings: the matching tile two columns to the right
    ctx.wr8(CLASS + 0x0507, 0x1f);
    assert_eq!(find_class_near(&mut ctx, 0x0505, 3, 0x1f, 0x1f), 0x0507);
    assert_eq!(find_class_1e_near(&mut ctx, 0x0505, 3), 0x0507);
    ctx.wr8(CLASS + 0x0503, 0x1f);
    ctx.wr8(CLASS + 0x0507, 0);
    assert_eq!(find_class_near(&mut ctx, 0x0505, 3, 0x1f, 0x1f), 0x0503, "left column");
    ctx.wr8(CLASS + 0x0503, 0);
    ctx.wr8(CLASS + 0x0305, 0x1f);
    assert_eq!(find_class_near(&mut ctx, 0x0505, 3, 0x1f, 0x1f), 0x0305, "top row");
    ctx.wr8(CLASS + 0x0305, 0);
    ctx.wr8(CLASS + 0x0705, 0x1f);
    assert_eq!(find_class_near(&mut ctx, 0x0505, 3, 0x1f, 0x1f), 0x0705, "bottom row");
}

// Fix C26: goods on the ground.

use crate::ai::test_world::{ai_world, class, fill_class, fixed_ai_world, set_class};

/// Food markers, and the most a tile holds.
const FOOD: u8 = 1;
const FULL: u32 = 0x1f;
const HERE: u16 = 0x2020;

/// The tiles with food, and how much.
fn food(ctx: &Ctx) -> Vec<(u16, u32)> {
    let all = (0..=0xffffu16).map(|t| (t, class(ctx, t)));
    all.filter(|(_, c)| c.0 == FOOD + 0x42).map(|(t, c)| (t, c.1 as u32)).collect()
}

/// Every tile up to `r` away from [`HERE`] is taken by something else, but for that one.
fn hem_in(ctx: &mut Ctx, r: u16) {
    for y in 0x20 - r..=0x20 + r {
        for x in 0x20 - r..=0x20 + r {
            set_class(ctx, y << 8 | x, 0x1c, 0);
        }
    }
    set_class(ctx, HERE, 0, 0);
}

#[test]
fn c26_goods_without_room_near_by_go_to_the_corner_of_the_map_without_the_fix() {
    let mut b = ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    hem_in(c, 5);
    crate::map::scan::add_markers(c, HERE, FOOD, 33);
    // The map has 64 by 64 tiles: nobody gets there.
    assert_eq!(food(c), [(HERE, FULL), (0xffff, 2)]);
}

#[test]
fn c26_goods_without_room_near_by_go_to_the_nearest_tile_that_has_some() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    hem_in(c, 5);
    // Six tiles off in the ring around it, but straight on is nearer than the corners.
    set_class(c, 0x1a1a, 0, 0);
    crate::map::scan::add_markers(c, HERE, FOOD, 33);
    assert_eq!(food(c), [(0x1a20, 2), (HERE, FULL)]);
    set_class(c, 0x1a20, 0x1c, 0);
    for t in [0x201a, 0x2026, 0x2620] {
        set_class(c, t, 0x1c, 0);
    }
    crate::map::scan::add_markers(c, HERE, FOOD, 1);
    assert_eq!(food(c), [(0x1a1f, 1), (HERE, FULL)]);
}

#[test]
fn c26_every_piece_of_a_heap_stays_on_the_map() {
    // In the middle, and in the corners of the map.
    for at in [HERE, 0, 0x003f, 0x3f3f] {
        let mut b = fixed_ai_world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        crate::layout::RNG_SEED.set(c, 1);
        crate::map::scan::add_markers(c, at, FOOD, 6000);
        let found = food(c);
        assert_eq!(found.iter().map(|f| f.1).sum::<u32>(), 6000, "{at:#x}");
        assert!(found.iter().all(|&(t, n)| t & 0xff < 64 && t >> 8 < 64 && n <= FULL), "{at:#x}");
    }
}

#[test]
fn c26_what_the_whole_map_has_no_room_for_is_lost() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // Every tile is full of food, but for one off the map, which does not count.
    fill_class(c, FOOD + 0x42);
    set_class(c, 0x2040, 0, 0);
    let before = food(c);
    add_marker(c, HERE, FOOD);
    assert_eq!(food(c), before);
    set_class(c, 0x3f3f, FOOD + 0x42, 0x1e);
    add_marker(c, HERE, FOOD);
    assert_eq!(food(c).len(), before.len());
    assert_eq!(class(c, 0x3f3f), (FOOD + 0x42, 0x1f), "the last tile of the map");
}

#[test]
fn c26_the_last_tile_of_a_full_size_map_is_no_answer_but_a_tile() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    MAP_WIDTH.set(c, 0x100);
    MAP_HEIGHT.set(c, 0x100);
    // It is full, and not the nearest one.
    hem_in(c, 5);
    set_class(c, 0xffff, FOOD + 0x42, 0x1f);
    crate::map::scan::add_markers(c, HERE, FOOD, 32);
    assert_eq!(food(c), [(0x1a20, 1), (HERE, FULL), (0xffff, FULL)]);
    // The only one with room, from the other end of the map.
    fill_class(c, 0x1c);
    set_class(c, 0, FOOD + 0x42, 0x1f);
    set_class(c, 0xffff, 0, 0);
    add_marker(c, 0, FOOD);
    assert_eq!(food(c), [(0, FULL), (0xffff, 1)]);
}

#[test]
fn c26_a_tile_counted_past_full_is_no_place_for_goods() {
    // A footprint's counter raises the byte of a full tile: as the start, and as the only tile near.
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    hem_in(c, 5);
    set_class(c, HERE, FOOD + 0x42, 0x20);
    set_class(c, 0x2121, FOOD + 0x42, 0x20);
    add_marker(c, HERE, FOOD);
    crate::map::scan::add_markers(c, HERE, FOOD, 2);
    assert_eq!(food(c), [(0x1a20, 3), (HERE, 0x20), (0x2121, 0x20)]);
}

#[test]
fn c26_goods_on_a_tile_of_another_kind_are_lost_as_ever() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    set_class(c, HERE, FOOD + 0x43, 1);
    crate::map::scan::add_markers(c, HERE, FOOD, 5);
    assert_eq!((food(c), class(c, HERE)), (vec![], (FOOD + 0x43, 1)));
}

#[test]
fn c26_the_count_of_an_empty_tile_starts_at_one() {
    // The bytes of empty tiles hold a random number from the start of the map.
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    set_class(c, HERE, 0, 3);
    add_marker(c, HERE, FOOD);
    assert_eq!(food(c), [(HERE, 1)]);
}

#[test]
fn c26_no_answer_is_not_the_last_tile_even_when_that_has_room() {
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    MAP_WIDTH.set(c, 0x100);
    MAP_HEIGHT.set(c, 0x100);
    hem_in(c, 5);
    set_class(c, 0xffff, 0, 0);
    crate::map::scan::add_markers(c, HERE, FOOD, 32);
    assert_eq!(food(c), [(0x1a20, 1), (HERE, FULL)]);
}

#[test]
fn c26_a_heap_that_grows_far_leaves_no_gap() {
    // Rings of radius 6, 7 and on are filled one after the other, none twice and none passed over.
    let mut b = fixed_ai_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    hem_in(c, 5);
    crate::map::scan::add_markers(c, HERE, FOOD, (1 + 48 + 10) * FULL as u16);
    let ring = |t: u16| ((t & 0xff) as i32 - 0x20).abs().max((t >> 8) as i32 - 0x20).max(0x20 - (t >> 8) as i32);
    let found = food(c);
    let in_ring = |r: i32| found.iter().filter(|f| ring(f.0) == r).count();
    assert!(found.iter().all(|f| f.1 == FULL));
    assert_eq!([in_ring(0), in_ring(6), in_ring(7), found.len()], [1, 48, 10, 59]);
}
