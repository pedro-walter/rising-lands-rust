use super::*;
use crate::port::testing::FlatBackend;

fn setup(ctx: &mut Ctx) {
    MAP_WIDTH.set(ctx, 100);
    MAP_HEIGHT.set(ctx, 80);
    VIEW_W.set(ctx, 20);
    VIEW_H.set(ctx, 10);
    MINIMAP_W.set(ctx, 50);
    MINIMAP_H.set(ctx, 40);
}

#[test]
fn points_scale_to_tiles() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    assert_eq!(tile_at(&mut ctx, 10, 20), (40 << 8) + 20);
    assert_eq!(tile_at(&mut ctx, 0, 0), 0);
}

#[test]
fn centring_keeps_the_view_on_the_map() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let (xo, yo) = (0x40_9000, 0x40_9002);
    centre_on(&mut ctx, 25, 20, xo, yo);
    assert_eq!((ctx.rd16(xo), ctx.rd16(yo)), (40, 36));
    centre_on(&mut ctx, 0, 0, xo, yo);
    assert_eq!((ctx.rd16(xo), ctx.rd16(yo)), (0, 0));
    centre_on(&mut ctx, 50, 40, xo, yo);
    assert_eq!((ctx.rd16(xo), ctx.rd16(yo)), (80, 70));
}

#[test]
fn clamp_moves_the_overlay_and_the_view_back() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    ctx.wr8(VIEW_OFFSET_DWORD + 3, 1);
    MINIMAP_X.set(&mut ctx, 5);
    MINIMAP_Y.set(&mut ctx, 500);
    VIEW_X.set(&mut ctx, 90);
    VIEW_Y.set(&mut ctx, 3);
    clamp(&mut ctx);
    // x below the border (32): set to it. y past the view height (10 * 32) less border, size, 2.
    assert_eq!(MINIMAP_X.get(&ctx), 32);
    assert_eq!(MINIMAP_Y.get(&ctx), 320 - 32 - 40 - 2);
    assert_eq!((VIEW_X.get(&ctx), VIEW_Y.get(&ctx)), (80, 3));
}

#[test]
fn position_size_and_relative_values() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    MINIMAP_X.set(&mut ctx, 10);
    MINIMAP_Y.set(&mut ctx, 20);
    position(&mut ctx, 0x40_9000, 0x40_9004);
    size(&mut ctx, 0x40_9008, 0x40_900c);
    set_relative(&mut ctx, 3, 25);
    assert_eq!((ctx.rd16(0x40_9000), ctx.rd16(0x40_9004)), (10, 20));
    assert_eq!((ctx.rd16(0x40_9008), ctx.rd16(0x40_900c)), (50, 40));
    assert_eq!((MINIMAP_REL_X.get(&ctx), MINIMAP_REL_Y.get(&ctx)), (7, 0xfffb));
}

#[test]
fn place_adds_the_relative_position_and_floors_negatives() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    MINIMAP_REL_X.set(&mut ctx, 3);
    MINIMAP_REL_Y.set(&mut ctx, 4);
    place(&mut ctx, 10, 5);
    assert_eq!((MINIMAP_X.get(&ctx), MINIMAP_Y.get(&ctx)), (13, 9));
    place(&mut ctx, 0xfff0, 0xfff0);
    assert_eq!((MINIMAP_X.get(&ctx), MINIMAP_Y.get(&ctx)), (0, 0));
}

#[test]
fn clearing_sets_the_shown_buffer_to_two_and_the_layers_to_zero() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    for (ptr, at) in [(BUF_SHOWN, 0x40_a000u32), (BUF_LAYER_B, 0x40_b000), (BUF_LAYER_C, 0x40_c000)] {
        ctx.wr32(ptr, at);
        ctx.wr8(at, 7);
        ctx.wr8(at + 1999, 7);
        ctx.wr8(at + 2000, 9);
    }
    clear_buffers(&mut ctx);
    assert_eq!((ctx.rd8(0x40_a000), ctx.rd8(0x40_a000 + 1999), ctx.rd8(0x40_a000 + 2000)), (2, 2, 9));
    assert_eq!((ctx.rd8(0x40_b000), ctx.rd8(0x40_b000 + 1999), ctx.rd8(0x40_b000 + 2000)), (0, 0, 9));
    assert_eq!((ctx.rd8(0x40_c000), ctx.rd8(0x40_c000 + 1999)), (0, 0));
}

#[test]
fn a_cell_tinted_for_a_clan_goes_to_layer_b_and_the_shown_buffer() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    for (ptr, at) in [(BUF_SHOWN, 0x40_a000u32), (BUF_LAYER_B, 0x40_b000), (BUF_LAYER_C, 0x40_c000)] {
        ctx.wr32(ptr, at);
    }
    ctx.wr8(crate::layout::sprites::TINT_COLOURS + 1, 0x21);
    // Tile (10, 20) lands on the pixel (5, 10), whose index multiplies the row by the height.
    paint_tile(&mut ctx, 1, 4, (20 << 8) | 10);
    assert_eq!((ctx.rd8(0x40_a000 + 405), ctx.rd8(0x40_b000 + 405)), (0x21, 0x21));
    assert_eq!(ctx.rd8(0x40_a000 + 406), 0, "the cell is one pixel here");
    // A mode past the table paints nothing.
    paint_tile(&mut ctx, 1, 9, (20 << 8) | 11);
    assert_eq!(ctx.rd8(0x40_b000 + 405 + 1), 0);
}

#[test]
fn allocating_gives_three_cleared_buffers() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    alloc_buffers(&mut ctx);
    let (a, b_, c) = (ctx.rd32(BUF_SHOWN), ctx.rd32(BUF_LAYER_B), ctx.rd32(BUF_LAYER_C));
    assert!(a != 0 && b_ != 0 && c != 0);
    assert_eq!((ctx.rd8(a), ctx.rd8(a + 1999), ctx.rd8(b_ + 5), ctx.rd8(c + 1999)), (2, 2, 0, 0));
}

#[test]
fn drawing_copies_the_shown_buffer_below_and_right_of_the_frame() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let (screen, shown) = (0x42_0000u32, 0x40_a000u32);
    SCREEN_BUFFER.set(&mut ctx, screen);
    ctx.wr32(BUF_SHOWN, shown);
    for i in 0..2000u32 {
        ctx.wr8(shown + i, 0x55);
    }
    MINIMAP_X.set(&mut ctx, 4);
    MINIMAP_Y.set(&mut ctx, 3);
    VIEW_X.set(&mut ctx, 10);
    VIEW_Y.set(&mut ctx, 8);
    crate::layout::map::VIEW_LIMIT_0.set(&mut ctx, 0x320);
    crate::layout::map::VIEW_LIMIT_1.set(&mut ctx, 0x258);
    draw(&mut ctx);
    // Row 0 starts one pixel in from the frame (800 bytes a screen row).
    assert_eq!(ctx.rd8(screen + 4 * 800 + 5), 0x55);
    assert_eq!(ctx.rd8(screen + (4 + 39) * 800 + 5 + 49), 0x55);
}

#[test]
fn every_paint_mode_reads_the_layers_and_fog() {
    use crate::layout::map::{FOG_MAPS, PLANE_PTRS, TERRAIN_IMAGE_VALUE, TILE_IMAGES_PTR};
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    crate::port::testing::sprite_screen(&mut ctx, 1..2);
    for (ptr, at) in [(BUF_SHOWN, 0x40_a000u32), (BUF_LAYER_B, 0x40_b000), (BUF_LAYER_C, 0x40_c000)] {
        ctx.wr32(ptr, at);
    }
    crate::layout::units::LIST_OWNER.set(&mut ctx, 1);
    for plane in 0..8u32 {
        PLANE_PTRS.set(&mut ctx, plane, 0x40_d000 + plane * 0x1000);
    }
    for clan in 0..4u32 {
        FOG_MAPS.set(&mut ctx, clan, 0x41_0000 + clan * 0x1000);
    }
    TILE_IMAGES_PTR.set(&mut ctx, 0x42_0000);
    TERRAIN_IMAGE_VALUE.set(&mut ctx, 0, 3);
    ctx.wr8(crate::layout::sprites::TINT_COLOURS + 1, 0x21);
    let tile = (20u16 << 8) | 10;
    // Clear planes and fog, then run every mode for the owner and a non-owner.
    for mode in 1..=7u8 {
        paint_tile(&mut ctx, 1, mode, tile);
        paint_tile(&mut ctx, 2, mode, tile);
    }
    // Layer B and C filled: mode 2 picks B, then C, then terrain.
    let idx = 405u32;
    ctx.wr8(0x40_b000 + idx, 9);
    ctx.wr8(0x40_c000 + idx, 8);
    paint_tile(&mut ctx, 1, 2, tile);
    assert_eq!(ctx.rd8(0x40_a000 + idx), 9);
    ctx.wr8(0x40_b000 + idx, 0);
    paint_tile(&mut ctx, 1, 2, tile);
    assert_eq!(ctx.rd8(0x40_a000 + idx), 8);
    // Fog and plane tests make some modes take the else branches.
    ctx.wr8(0x41_1000 + idx, 0x1f);
    ctx.wr8(0x40_d000 + 0x1000 + idx, 0x1f);
    for mode in [4u8, 5, 6, 7] {
        paint_tile(&mut ctx, 1, mode, tile);
    }
    ctx.wr8(0x41_1000 + idx, 0);
    for mode in [5u8, 7] {
        paint_tile(&mut ctx, 1, mode, tile);
    }
}
