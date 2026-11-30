use super::*;
use crate::layout::sprites::{SCREEN_BUFFER, SCREEN_STRIDE, SPRITE_TABLE};
use crate::port::testing::FlatBackend;

const SCREEN: u32 = 0x0070_0000;
const TABLE: u32 = 0x0060_0000;
const STRIDE: u32 = 800;

/// One-pixel sprites for the indices the counters use, each drawing its low index byte.
fn setup(ctx: &mut Ctx) {
    SCREEN_STRIDE.set(ctx, STRIDE);
    SCREEN_BUFFER.set(ctx, SCREEN);
    SPRITE_TABLE.set(ctx, TABLE);
    for index in 0x2a21u32..0x2a60 {
        let rec = 0x0062_0000 + (index - 0x2a21) * 0x20;
        let px = 0x0061_0000 + (index - 0x2a21) * 0x10;
        ctx.wr32(TABLE + (index - 1) * 4, rec);
        ctx.wr16(rec, 1);
        ctx.wr16(rec + 2, 1);
        ctx.wr32(rec + 8, px);
        ctx.wr8(px, 0xff);
        ctx.wr8(px + 1, index as u8);
    }
}

fn pixel(ctx: &Ctx, x: u32, y: u32) -> u8 {
    ctx.rd8(SCREEN + y * STRIDE + x)
}

#[test]
fn numbers_drop_leading_zeros() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    draw_number(&mut ctx, 20, 5, 100);
    assert_eq!([pixel(&ctx, 20, 5), pixel(&ctx, 32, 5), pixel(&ctx, 44, 5)], [0x24, 0x22, 0x22]);
    draw_number(&mut ctx, 20, 15, 5);
    // The third place is a blank, the last one the digit.
    assert_eq!([pixel(&ctx, 20, 15), pixel(&ctx, 32, 15)], [0x21, 0x2c]);
    draw_number(&mut ctx, 20, 25, 1234);
    assert_eq!([20u32, 32, 44, 56].map(|x| pixel(&ctx, x, 25)), [0x24, 0x26, 0x28, 0x2a]);
}

#[test]
fn stock_counters_show_marks_for_thousands() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    setup(&mut ctx);
    let entry = STOCKPILE + (2 * 4 + 1) * 8;
    ctx.wr16(entry + 4, 1234);
    draw_stock_counter(&mut ctx, 10, 30, 1, 2);
    // One mark above the first digit, then the digits 2, 3, 4 (second sprites with bit clear).
    assert_eq!(pixel(&ctx, 22, 21), 0x3c);
    assert_eq!([22u32, 34, 46].map(|x| pixel(&ctx, x, 30)), [0x26, 0x28, 0x2a]);
    // A bit set in the flags picks the next sprite of its place; a leading zero with its bit
    // clear is blanks.
    ctx.wr16(entry + 4, 7);
    ctx.wr8(entry + 6, 0b0001);
    draw_stock_counter(&mut ctx, 10, 50, 1, 2);
    assert_eq!([10u32, 22, 34, 46].map(|x| pixel(&ctx, x, 50)), [0, 0x21, 0x21, 0x31]);
    ctx.wr8(entry + 6, 0b0100);
    draw_stock_counter(&mut ctx, 10, 60, 1, 2);
    assert_eq!([22u32, 34, 46].map(|x| pixel(&ctx, x, 60)), [0x23, 0x22, 0x30]);
}
