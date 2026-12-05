use super::*;
use crate::layout::map::{VIEW_H, VIEW_W, VIEW_X, VIEW_Y};
use crate::layout::units::LIST_OWNER;
use crate::port::testing::{FlatBackend, pixel, sprite_screen};

const TABLE: u32 = 0x40_8000;
const LIST: u32 = 0x40_7000;

fn setup(ctx: &mut Ctx) {
    PROJECTILES_PTR.set(ctx, TABLE);
    LIST_OWNER.set(ctx, 0);
    VIEW_X.set(ctx, 0);
    VIEW_Y.set(ctx, 0);
    VIEW_W.set(ctx, 25);
    VIEW_H.set(ctx, 19);
}

fn put(ctx: &mut Ctx, i: u32, kind: u8, tile_x: u16, tile_y: u16) -> Projectile {
    let r = record(ctx, i);
    r.set_kind(ctx, kind);
    r.set_active(ctx, 1);
    r.set_x(ctx, tile_x * 32);
    r.set_y(ctx, tile_y * 32);
    r
}

#[test]
fn collect_lists_records_in_view_sorted_by_tile() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    put(&mut ctx, 0, 1, 5, 4);
    put(&mut ctx, 1, 1, 9, 1);
    put(&mut ctx, 2, 1, 3, 4);
    put(&mut ctx, 3, 1, 90, 90); // out of view
    record(&ctx, 4).set_active(&mut ctx, 0);
    assert_eq!(collect_visible(&mut ctx, LIST), 3);
    let order: Vec<u16> = (0..3).map(|i| ctx.rd16(LIST + i * 2)).collect();
    assert_eq!(order, vec![1, 2, 0]);
}

#[test]
fn collect_skips_fogged_tiles_and_ties_go_to_the_later_record() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // Fog map of clan 0 (entry 4 of the plane pointers): tile (7, 2) is covered.
    ctx.wr32(0x507d88, 0x41_0000);
    ctx.wr8(0x41_0000 + (2 << 8 | 7), 1);
    put(&mut ctx, 0, 1, 6, 2);
    put(&mut ctx, 1, 1, 7, 2);
    put(&mut ctx, 2, 1, 6, 2);
    assert_eq!(collect_visible(&mut ctx, LIST), 2);
    assert_eq!((ctx.rd16(LIST), ctx.rd16(LIST + 2)), (2, 0), "an equal key takes the later record as the minimum");
}

#[test]
fn draw_puts_the_sprite_of_a_kind_at_its_offset() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    sprite_screen(&mut ctx, 0x2000..0x2d00);
    // Kind 0x10: sprite 0x2aca + counter at the position itself.
    let r = put(&mut ctx, 0, 0x10, 10, 8);
    r.set_frame(&mut ctx, 2);
    draw(&mut ctx, 0);
    assert_eq!(pixel(&ctx, 320, 256), 0xcc);
    // Kind 1: nine pixels left and seven up, sprite 0x2a7c.
    put(&mut ctx, 1, 1, 10, 8);
    draw(&mut ctx, 1);
    assert_eq!(pixel(&ctx, 311, 249), 0x7c);
    // The view origin moves it.
    VIEW_X.set(&mut ctx, 2);
    put(&mut ctx, 2, 0x11, 10, 8);
    draw(&mut ctx, 2);
    assert_eq!(pixel(&ctx, 320 - 64 - 9, 256 - 7), 0x80);
}

#[test]
fn draw_variants_lift_and_shade() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    sprite_screen(&mut ctx, 0x1e00..0x2d00);
    // Kind 0x18: the variant picks a row of 32 sprites.
    let r = put(&mut ctx, 0, 0x18, 20, 15);
    r.set_variant(&mut ctx, 5);
    draw(&mut ctx, 0);
    assert_eq!(pixel(&ctx, 640 - 0x4b, 480 - 0x34), (0x2155u32 + 64) as u8);
    // Kind 2: lifted by the dword at +0x24 over 256.
    let r = put(&mut ctx, 1, 2, 4, 4);
    r.set_dword_24(&mut ctx, 0x300);
    draw(&mut ctx, 1);
    assert_eq!(pixel(&ctx, 128 - 9, 128 - 7 - 3), 0x80);
    // Kind 0x1f shades twice: the pixel under the second is shaded.
    ctx.wr8(crate::port::testing::SCREEN + 100 * 800 + 100, 0x10);
    let r = put(&mut ctx, 2, 0x1f, 3, 3);
    r.set_frame(&mut ctx, 0);
    draw(&mut ctx, 2);
    // A kind that draws nothing, and inactive records.
    put(&mut ctx, 3, 0x1c, 3, 3);
    draw(&mut ctx, 3);
    record(&ctx, 5).set_active(&mut ctx, 0);
    draw(&mut ctx, 5);
}

#[test]
fn draw_shades_and_multi_sprite_kinds() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    sprite_screen(&mut ctx, 0x1e00..0x2d00);
    for kind in [9u8, 0x0d, 0x1d, 0x1e, 0x20, 0x1b, 0x19, 6, 7, 8, 0x14, 0x22] {
        put(&mut ctx, 0, kind, 8, 8);
        draw(&mut ctx, 0);
    }
    // Kind 0x1d: three shaded sprites 32 frames apart at the same spot.
    let r = put(&mut ctx, 1, 0x1d, 12, 12);
    r.set_frame(&mut ctx, 0);
    draw(&mut ctx, 1);
    assert_eq!(pixel(&ctx, 384 - 8, 384 - 8), 0x80);
}
