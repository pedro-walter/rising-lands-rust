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
