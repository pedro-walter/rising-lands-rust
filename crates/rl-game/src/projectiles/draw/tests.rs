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
fn draw_variants_and_lift() {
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
}

#[test]
fn every_kind_has_its_sprites_and_offsets() {
    use crate::layout::sprites::REMAP_B;
    use crate::port::testing::{clear_screen, drawn};
    // Black shaded through the first and through the second colour table.
    const A: u8 = 0x80;
    const B: u8 = 0x40;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    sprite_screen(&mut ctx, 0x1e00..0x2d00);
    for v in 0..=255u8 {
        ctx.wr8(0x0063_0200 + v as u32, v ^ B);
    }
    REMAP_B.set(&mut ctx, 0x0063_0200);
    // Frame 2 and variant 5 (two rows of 32 or four of 8 further), 3 pixels high.
    for kind in 0..=0x23 {
        // The sprites (the low byte is the colour drawn) with their distance up and left.
        let want: Vec<(u32, u32, u8)> = match kind {
            1 => vec![(9, 7, 0x7c + 2)],
            2..=5 => vec![(9, 7 + 3, 0x80 + (kind - 2) * 4 + 2)],
            6 => vec![(0, 0, 0x75 + 2)],
            7 => vec![(0x14, 0, 0x95 + 2)],
            8 => vec![(0x18, 0x10, 0xb5 + 2)],
            // The shadow on the ground.
            9..=0xd => vec![(1, 1 + 3, 0x87 + kind), (1, 1, A)],
            0xe => vec![(0, 0, 0x9a + 2)],
            0xf => vec![(0, 0, 0xba + 2)],
            0x10 => vec![(0, 0, 0xca + 2)],
            0x11 => vec![(9, 7, 0x80 + 2)],
            0x12 => vec![(0x25, 0x26, 0x15 + 2)],
            0x13 => vec![(0x21, 0x1f, 0x35 + 2)],
            0x14 => vec![(5, 5, 0x5d + 2)],
            0x15 => vec![(6, 6, 0x55 + 2)],
            0x16 => vec![(3, 3, 0x65 + 2)],
            0x17 => vec![(4, 4, 0x6d + 2)],
            0x18 => vec![(0x4b, 0x34, 0x55 + 2 + 0x40)],
            0x19 => vec![(0x5b, 0x3b, 0x55 + 2 + 0x40)],
            0x1a => vec![(0, 0, 0xda + 2)],
            0x1b => vec![(0x44, 0x31, 0xb5 + 2 + 0x20)],
            // Three on top of each other.
            0x1d => vec![(8, 8, B)],
            0x1e => vec![(0x21, 0x21, B)],
            0x1f => vec![(0x18, 0x10, A), (0, 0, A)],
            0x20 => vec![(0x18, 0x10, B), (0, 0, B)],
            0x22 => vec![(0x51, 0x36, 0xd5 + 2)],
            _ => vec![],
        };
        let want: Vec<_> = want.into_iter().map(|(dx, dy, v)| (320 - dx, 256 - dy, v)).collect();
        let r = put(&mut ctx, 0, kind, 10, 8);
        r.set_frame(&mut ctx, 2);
        r.set_variant(&mut ctx, 5);
        r.set_dword_24(&mut ctx, 0x3ff);
        clear_screen(&mut ctx);
        draw(&mut ctx, 0);
        assert_eq!(drawn(&ctx), want, "kind {kind:#x}");
    }
}

#[test]
fn draw_skips_what_is_not_in_use_or_under_the_fog() {
    use crate::layout::map::FOG_MAPS;
    use crate::port::testing::drawn;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    sprite_screen(&mut ctx, 0x1e00..0x2d00);
    FOG_MAPS.set(&mut ctx, 0, 0x41_0000);
    let r = put(&mut ctx, 0, 0x10, 10, 8);
    r.set_active(&mut ctx, 0);
    draw(&mut ctx, 0);
    r.set_active(&mut ctx, 1);
    ctx.wr8(0x41_0000 + 0x080a, 1);
    draw(&mut ctx, 0);
    assert_eq!(drawn(&ctx), []);
    ctx.wr8(0x41_0000 + 0x080a, 0x20);
    draw(&mut ctx, 0);
    assert_eq!(drawn(&ctx).len(), 1);
}

#[test]
fn collect_takes_a_margin_around_the_view() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    VIEW_X.set(&mut ctx, 10);
    VIEW_Y.set(&mut ctx, 20);
    // Two tiles more on the right and ten below, for what stands high.
    for (x, y, seen) in [
        (10, 20, true),
        (9, 20, false),
        (10, 19, false),
        (10 + 25 + 1, 20, true),
        (10 + 25 + 2, 20, false),
        (10, 20 + 19 + 9, true),
        (10, 20 + 19 + 10, false),
    ] {
        put(&mut ctx, 0, 1, x, y);
        assert_eq!(collect_visible(&mut ctx, LIST), seen as u32, "({x}, {y})");
    }
}
