//! Tests for the map ports that no captured scenario calls (the others are difftested).

use super::*;
use crate::port::testing::FlatBackend;

#[test]
fn centre_view_clamps_each_axis() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    VIEW_W.set(&mut ctx, 20);
    VIEW_H.set(&mut ctx, 12);
    centre_view(&mut ctx, 0x2840);
    assert_eq!((VIEW_X.get(&ctx), VIEW_Y.get(&ctx)), (0x40 - 10, 0x28 - 6));
    centre_view(&mut ctx, 0x0302);
    assert_eq!((VIEW_X.get(&ctx), VIEW_Y.get(&ctx)), (0, 0));
    centre_view(&mut ctx, 0x20f8);
    assert_eq!((VIEW_X.get(&ctx), VIEW_Y.get(&ctx)), (0xf8 - 10, 0x20 - 6));
    // The high clamps cannot be reached with a byte coordinate (the slip in the y one is kept).
    centre_view(&mut ctx, 0xff10);
    assert_eq!((VIEW_X.get(&ctx), VIEW_Y.get(&ctx)), (6, 0xff - 6));
}

#[test]
fn the_tile_tables_are_allocated_reset_and_freed() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_tile_tables(&mut ctx);
    for ptr in [TILE_CLASS_PTR, TILE_IMAGES_PTR, TILE_FLAGS_PTR, TILE_AUX_PTR, TILE_IMAGE_FLAGS_PTR] {
        assert_ne!(ptr.get(&ctx), 0);
    }
    for k in 0..4 {
        assert_ne!(PLANE_PTRS.get(&ctx, k), 0);
        assert_ne!(FOG_MAPS.get(&ctx, k), 0);
        assert_ne!(PLANE_PTRS.get(&ctx, 8 + k), 0);
    }
    // The planes were reset: the fog and planes 0 to 3 hold 0x1f, the class table 0.
    assert_eq!(ctx.rd8(FOG_MAPS.get(&ctx, 2) + 0x1234), 0x1f);
    assert_eq!(ctx.rd8(TILE_CLASS_PTR.get(&ctx) + 0x1234), 0);
    free_tile_tables(&mut ctx);
}
