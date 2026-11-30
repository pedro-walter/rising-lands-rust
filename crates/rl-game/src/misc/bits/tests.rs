use super::*;
use crate::port::testing::FlatBackend;

#[test]
fn words_swap_and_digits_round_trip() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr16(0x60_0000, 0x1111);
    ctx.wr16(0x60_0002, 0x2222);
    swap_words(&mut ctx, 0x60_0000, 0x60_0002);
    assert_eq!((ctx.rd16(0x60_0000), ctx.rd16(0x60_0002)), (0x2222, 0x1111));
    swap_words(&mut ctx, 0x60_0000, 0x60_0000);
    assert_eq!(ctx.rd16(0x60_0000), 0x2222);

    digits_of(&mut ctx, 0x60_0010, 4071);
    assert_eq!([0, 1, 2, 3].map(|i| ctx.rd8(0x60_0010 + i)), [1, 7, 0, 4]);
    digits_value(&mut ctx, 0x60_0020, 0x60_0010);
    assert_eq!(ctx.rd16(0x60_0020), 4071);
    digits_of(&mut ctx, 0x60_0010, 65535);
    assert_eq!([0, 1, 2, 3].map(|i| ctx.rd8(0x60_0010 + i)), [5, 3, 5, 65]);
    digits_value(&mut ctx, 0x60_0020, 0x60_0010);
    assert_eq!(ctx.rd16(0x60_0020), 65535);
}

#[test]
fn bits_set_clear_and_read() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr8(0x60_0000, 0b0101);
    set_bit(&mut ctx, 0x60_0000, 1, 1);
    assert_eq!(ctx.rd8(0x60_0000), 0b0111);
    set_bit(&mut ctx, 0x60_0000, 0, 0);
    assert_eq!(ctx.rd8(0x60_0000), 0b0110);
    set_bit(&mut ctx, 0x60_0000, 2, 2);
    set_bit(&mut ctx, 0x60_0000, 9, 1);
    set_bit(&mut ctx, 0x60_0000, 9, 0);
    assert_eq!(ctx.rd8(0x60_0000), 0b0110);
    assert_eq!([0, 1, 2, 3, 8].map(|i| get_bit(&mut ctx, 0b0110, i)), [0, 1, 1, 0, 0]);
}

#[test]
fn the_list_cursor_stays_inside_the_list() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    LIST_COUNT.set(&mut ctx, 3);
    set_cursor(&mut ctx, 1);
    step_cursor(&mut ctx, -1);
    step_cursor(&mut ctx, -1);
    assert_eq!(LIST_CURSOR.get(&ctx), 0);
    step_cursor(&mut ctx, 1);
    step_cursor(&mut ctx, 1);
    step_cursor(&mut ctx, 1);
    assert_eq!(LIST_CURSOR.get(&ctx), 2);
    step_cursor(&mut ctx, 5);
    assert_eq!((LIST_CURSOR.get(&ctx), list_count(&mut ctx)), (2, 3));
    noop_4611e5(&mut ctx);
}
