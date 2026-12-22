use super::*;
use crate::port::testing::FlatBackend;

const SCREEN: u32 = 0x0070_0000;
const TABLE: u32 = 0x0060_0000;
const STRIDE: u32 = 16;

fn setup(ctx: &mut Ctx) {
    SCREEN_STRIDE.set(ctx, STRIDE);
    SCREEN_BUFFER.set(ctx, SCREEN);
    SPRITE_TABLE.set(ctx, TABLE);
    ctx.wr16(VIEW_LIMITS, 16);
    ctx.wr16(VIEW_LIMITS + 2, 8);
    // The clip rectangle: top row, bottom row, left column, right column.
    ctx.wr16(VIEW_RECT, 0);
    ctx.wr16(VIEW_RECT + 2, 7);
    ctx.wr16(VIEW_RECT + 4, 0);
    ctx.wr16(VIEW_RECT + 6, 15);
}

/// Sprite `index` (1-based) of `w` by `h` with the pixel data `data` at 0x61_0000 + 0x100 * index.
fn put_sprite(ctx: &mut Ctx, index: u32, w: u16, h: u16, data: &[u8]) {
    let rec = 0x0062_0000 + index * 0x20;
    let px = 0x0061_0000 + index * 0x100;
    ctx.wr32(TABLE + (index - 1) * 4, rec);
    ctx.wr16(rec, w);
    ctx.wr16(rec + 2, h);
    ctx.wr32(rec + 8, px);
    for (i, v) in data.iter().enumerate() {
        ctx.wr8(px + i as u32, *v);
    }
}

fn row(ctx: &Ctx, y: u32) -> Vec<u8> {
    (0..STRIDE).map(|x| ctx.rd8(SCREEN + y * STRIDE + x)).collect()
}

#[test]
fn size_and_pixel_copy() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    put_sprite(&mut ctx, 1, 5, 3, &[1, 2, 3, 4]);
    put_sprite(&mut ctx, 2, 5, 3, &[9, 9, 9, 9]);
    size(&mut ctx, 1, 0x63_0000, 0x63_0002);
    assert_eq!((ctx.rd16(0x63_0000), ctx.rd16(0x63_0002)), (5, 3));
    copy_pixels(&mut ctx, 2, 1);
    assert_eq!(ctx.rd8(0x0061_0200 + 3), 4);
    assert_eq!(ctx.rd8(0x0061_0200 + 0x41f), 0);
}

#[test]
fn rectangles_are_clipped_to_the_view_limits() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let img: Vec<u8> = (1..=6).collect();
    for (i, v) in img.iter().enumerate() {
        ctx.wr8(0x64_0000 + i as u32, *v);
    }
    // 3 by 2 at (-1, 7): only the pixels inside the 16 by 8 view are drawn.
    put_rect(&mut ctx, 0xffff, 7, 3, 2, 0x64_0000);
    assert_eq!(&row(&ctx, 7)[..3], &[2, 3, 0]);
    assert_eq!(&row(&ctx, 8)[..3], &[0, 0, 0]);
    // Read it back.
    get_rect(&mut ctx, 0xffff, 7, 3, 2, 0x65_0000);
    let back: Vec<u8> = (0..6).map(|i| ctx.rd8(0x65_0000 + i)).collect();
    assert_eq!(back, [0, 2, 3, 0, 0, 0]);
    // The last column of the view is drawn, the one past it is not.
    put_rect(&mut ctx, 14, 0, 3, 1, 0x64_0000);
    assert_eq!((&row(&ctx, 0)[14..], row(&ctx, 1)[0]), (&[1, 2][..], 0));
}

#[test]
fn tiles_and_remaps() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    for r in 0..0x20u32 {
        for c in 0..0x21u32 {
            ctx.wr8(0x66_0000 + r * 0x21 + c, (r + c) as u8);
        }
    }
    put_tile(&mut ctx, SCREEN, 0x66_0000);
    assert_eq!(ctx.rd8(SCREEN), 1);
    assert_eq!(ctx.rd8(SCREEN + STRIDE + 2), 4);
    for i in 0..256u32 {
        ctx.wr8(0x67_0000 + i, (255 - i) as u8);
    }
    ctx.wr8(0x68_0000, 1);
    ctx.wr8(0x68_0001, 2);
    for (f, g) in
        [(remap_a as fn(&mut Ctx, u32, u32), REMAP_A), (remap_b, REMAP_B), (remap_c, REMAP_C), (remap_d, REMAP_D)]
    {
        g.set(&mut ctx, 0x67_0000);
        ctx.wr8(0x68_0000, 1);
        ctx.wr8(0x68_0001, 2);
        f(&mut ctx, 0x68_0000, 2);
        assert_eq!((ctx.rd8(0x68_0000), ctx.rd8(0x68_0001)), (254, 253));
        f(&mut ctx, 0x68_0000, 0);
        assert_eq!(ctx.rd8(0x68_0000), 254);
    }
}

#[test]
fn half_size_draws_every_other_pixel() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // 4 by 2: row 0 is a skip of 0 (ignored), a literal run of 4; row 1 likewise.
    let data = [0u8, 0xfc, 10, 11, 12, 13, 0xfc, 20, 21, 22, 23];
    put_sprite(&mut ctx, 1, 4, 2, &data);
    draw_half_plain(&mut ctx, 0, 0, 1);
    assert_eq!(&row(&ctx, 0)[..3], &[10, 12, 0]);
    assert_eq!(&row(&ctx, 1)[..3], &[0, 0, 0]);
    for i in 0..256u32 {
        ctx.wr8(0x67_0000 + i, (i + 1) as u8);
    }
    REMAP_B.set(&mut ctx, 0x67_0000);
    draw_half_remapped(&mut ctx, 0, 3, 1);
    assert_eq!(&row(&ctx, 3)[..3], &[11, 13, 0]);
}

#[test]
fn clipped_sprite_blit_and_its_returns() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    // 4 by 2: row 0: skip 1, literals 2 3 4 (3 pixels); row 1: literals 5 6 7 8.
    let data = [1u8, 0xfd, 2, 3, 4, 0xfc, 5, 6, 7, 8];
    put_sprite(&mut ctx, 1, 4, 2, &data);
    assert_eq!(draw_clipped(&mut ctx, 2, 1, 1, 1), 0x0062_0020);
    assert_eq!(&row(&ctx, 1)[..8], &[0, 0, 0, 2, 3, 4, 0, 0]);
    assert_eq!(&row(&ctx, 2)[2..6], &[5, 6, 7, 8]);
    // Off the right and bottom: the input ECX comes back; off the left: the record.
    assert_eq!(draw_clipped(&mut ctx, 16, 0, 1, 1), 1);
    assert_eq!(draw_clipped(&mut ctx, 0, 8, 1, 1), 1);
    assert_eq!(draw_clipped(&mut ctx, 0xfff0, 0, 1, 1), 0x0062_0020);
    assert_eq!(draw_clipped(&mut ctx, 0, 0xfff0, 1, 1), 0x0062_0020);
    // Clipping on the left drops the pixels outside; the fast path fits a run inside.
    for y in 0..3 {
        for x in 0..STRIDE {
            ctx.wr8(SCREEN + y * STRIDE + x, 0);
        }
    }
    draw_clipped(&mut ctx, 0xffff, 0, 1, 1);
    assert_eq!(&row(&ctx, 0)[..4], &[2, 3, 4, 0]);
    assert_eq!(&row(&ctx, 1)[..4], &[6, 7, 8, 0]);
    // The right edge clips the last pixels of a run.
    draw_clipped(&mut ctx, 14, 1, 1, 1);
    assert_eq!(&row(&ctx, 1)[12..], &[0, 0, 0, 2]);
    // Nothing spills into the next rows.
    assert_eq!((&row(&ctx, 2)[..2], &row(&ctx, 3)[..2]), (&[0, 0][..], &[0, 0][..]));
    // Without the clip flag the 800 by 600 limits apply and the return is 0x257 when far below.
    assert_eq!(draw_clipped(&mut ctx, 0, 0x300, 1, 0), 0x257);
}

#[test]
fn a_sprite_can_be_drawn_into_another() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let data = [1u8, 0xfe, 7, 8, 0xfd, 4, 5, 6];
    put_sprite(&mut ctx, 1, 3, 2, &data);
    put_sprite(&mut ctx, 2, 3, 2, &[0; 16]);
    draw_into(&mut ctx, 2, 1);
    let out: Vec<u8> = (0..8).map(|i| ctx.rd8(0x0061_0200 + i)).collect();
    assert_eq!(out, [0, 0, 7, 8, 0, 4, 5, 6]);
}

#[test]
fn tint_tables_are_built_and_used() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for t in 0..5u32 {
        ctx.wr32(TINT_TABLES + t * 4, 0x0060_0000 + t * 0x100);
    }
    for i in 0..32u32 {
        ctx.wr8(TINT_SOURCE + i, 0x40 + i as u8);
    }
    init_tint_tables(&mut ctx);
    assert_eq!(ctx.rd8(0x0060_0000 + 77), 77, "table 0 is the identity");
    assert_eq!(ctx.rd8(0x0060_0100 + 0xa3), 0x43, "table 1 takes the first run");
    assert_eq!(ctx.rd8(0x0060_0200 + 0xa1), 0x49, "table 2 the second");
    assert_eq!(ctx.rd8(0x0060_0300 + 0xa7), 0x57, "table 3 the third");
    assert_eq!(ctx.rd8(0x0060_0400 + 0xa5), 0x2f, "table 4 is 0x2f");
    assert_eq!([0, 1, 2, 3, 4].map(|i| tint_colour(&mut ctx, i)), [0xa0, 0x40, 0x48, 0x50, 0x2f]);
    assert_eq!(tint_colour(&mut ctx, 0xc8), 0x1e);

    ctx.wr8(0x0061_0000, 3);
    ctx.wr8(0x0061_0001, 0xa1);
    remap_copy(&mut ctx, 0x0061_0010, 0x0061_0000, 2, 1);
    assert_eq!((ctx.rd8(0x0061_0010), ctx.rd8(0x0061_0011)), (3, 0x41));
    remap_copy(&mut ctx, 0x0061_0020, 0x0061_0000, 0, 1);
    assert_eq!(ctx.rd8(0x0061_0020), 0);
}

#[test]
fn remap_d_follows_the_brightness() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    REMAP_D.set(&mut ctx, 0x0060_0000);
    for i in 0..256u32 {
        let v = i as u8;
        ctx.wr8(0x0062_0000 + i * 3, v);
        ctx.wr8(0x0062_0000 + i * 3 + 1, v);
        ctx.wr8(0x0062_0000 + i * 3 + 2, v);
    }
    build_remap_d(&mut ctx, 0x0062_0000);
    assert_eq!((ctx.rd8(0x0060_0000), ctx.rd8(0x0060_0080), ctx.rd8(0x0060_00ff)), (0x2f, 0x2f - 16, 0x2f - 31));
}

#[test]
fn rows_above_the_clip_rectangle_are_skipped() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    ctx.wr16(VIEW_RECT, 3);
    // 4 by 4: a skip and a literal run in each of the two hidden rows, then two shown.
    let data = [1u8, 0xfd, 2, 3, 4, 0xfc, 5, 6, 7, 8, 0xfc, 9, 10, 11, 12, 2, 0xfe, 13, 14];
    put_sprite(&mut ctx, 1, 4, 4, &data);
    assert_eq!(draw_clipped(&mut ctx, 2, 1, 1, 1), 0x0062_0020);
    assert_eq!(&row(&ctx, 1)[..8], &[0; 8]);
    assert_eq!(&row(&ctx, 2)[..8], &[0; 8]);
    assert_eq!(&row(&ctx, 3)[..8], &[0, 0, 9, 10, 11, 12, 0, 0]);
    assert_eq!(&row(&ctx, 4)[..8], &[0, 0, 0, 0, 13, 14, 0, 0]);
    // Entirely above the rectangle: the record, and nothing drawn.
    ctx.wr16(VIEW_RECT, 7);
    assert_eq!(draw_clipped(&mut ctx, 2, 0, 1, 1), 0x0062_0020);
    assert_eq!(&row(&ctx, 3)[..8], &[0, 0, 9, 10, 11, 12, 0, 0]);
    assert_eq!(&row(&ctx, 0)[..8], &[0; 8]);
}

#[test]
fn rle_rows_remap_the_literals_into_a_record() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    const FIELDS: u32 = 0x0063_0000;
    const OUT: u32 = 0x0064_0000;
    const DATA: u32 = 0x0065_0000;
    crate::layout::map::RECORD_FIELD.set(&mut ctx, FIELDS);
    for (i, rec) in [0x0066_0000u32, 0x0066_0100].into_iter().enumerate() {
        ctx.wr32(FIELDS + i as u32 * 4, rec);
    }
    ctx.wr32(0x0066_0000 + 8, OUT);
    ctx.wr16(0x0066_0100, 4);
    ctx.wr16(0x0066_0102, 2);
    ctx.wr32(0x0066_0100 + 8, DATA);
    // Row 0: skip 1, map two bytes, skip 1; row 1: map four.
    ctx.wr_bytes(DATA, &[1, 0xfe, 9, 9, 1, 0xfc, 9, 9, 9, 9]);
    REMAP_A.set(&mut ctx, 0x0067_0000);
    for v in 0..=255u8 {
        ctx.wr8(0x0067_0000 + v as u32, v.wrapping_add(1));
    }
    for i in 0..12 {
        ctx.wr8(OUT + i, 10 + i as u8);
    }
    draw_rle_rows(&mut ctx, 1, 2);
    let out: Vec<u8> = (0..11).map(|i| ctx.rd8(OUT + i)).collect();
    // The destination is one byte on at the start of each row: offsets 2 and 3, then 6 to 9.
    assert_eq!(out, [10, 11, 13, 14, 14, 15, 17, 18, 19, 20, 20]);
}

#[test]
fn outline_corners_in_the_wrong_order_are_swapped() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    outline_rect(&mut ctx, 4, 3, 1, 1, 7, 0);
    assert_eq!(&row(&ctx, 1)[..6], &[0, 7, 7, 7, 7, 0]);
    assert_eq!(&row(&ctx, 2)[..6], &[0, 7, 0, 0, 7, 0]);
    assert_eq!(&row(&ctx, 3)[..6], &[0, 7, 7, 7, 7, 0]);
    assert_eq!(&row(&ctx, 4)[..6], &[0; 6]);
}

#[test]
fn a_divided_palette_saturates() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    const POINTS: u32 = 0x0064_0000;
    REMAP_B.set(&mut ctx, 0x0067_0000);
    LOG_COUNT.set(&mut ctx, 0);
    // Entry 1 is white, entry 2 mid grey, the rest black.
    ctx.wr_bytes(POINTS + 3, &[0xff, 0xff, 0xff, 100, 100, 100]);
    divided_remap_b(&mut ctx, POINTS, 10);
    // 100 * 100 / 10 is over 0xff: white. Black becomes 0x1e, nearest to black.
    assert_eq!((ctx.rd8(0x0067_0002), ctx.rd8(0x0067_0001), ctx.rd8(0x0067_0000)), (1, 1, 0));
}
