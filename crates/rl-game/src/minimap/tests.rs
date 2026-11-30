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
