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
