use super::*;
use crate::port::testing::FlatBackend;

#[test]
fn grid_rows_and_the_second_set_starts_four_rows_down() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    grid_a_set(&mut ctx, 2, 3);
    assert_eq!(ctx.rd8(GRID_8X5 + 10 + 3), 1);
    assert_eq!(grid_a_reg(&mut ctx, 2, 3), 1);
    assert_eq!(grid_a_reg(&mut ctx, 2, 0x0103), 0x100, "(col & 0xff00) | cell, the cell at col 0x103 is 0");
    grid_b_set(&mut ctx, 0, 1);
    assert_eq!(ctx.rd8(GRID_8X5 + 20 + 1), 1, "row 0 of the second set is row 4");
    assert_eq!(grid_b_reg(&mut ctx, 0, 1), 1);
    grid_clear_row(&mut ctx, 2);
    assert_eq!(grid_a_reg(&mut ctx, 2, 3), 0);
    grid_clear_all(&mut ctx);
    assert_eq!(ctx.rd8(GRID_8X5 + 21), 0);
}

#[test]
fn reset_type_flags_clears_both_tables_and_the_grid() {
    let mut b = crate::port::testing::FlatBackend::default();
    let mut ctx = b.ctx();
    let (pairs, enabled) = (crate::layout::units::KIND_PAIR_FLAGS, 0x4dfad4u32);
    for i in 0..4 * 0x1a + 1 {
        ctx.wr8(pairs + i, 0xff);
    }
    for i in 0..4 * 0x16 + 1 {
        ctx.wr8(enabled + i, 0xff);
    }
    ctx.wr8(GRID_8X5 + 39, 0xff);
    reset_type_flags(&mut ctx);
    assert_eq!((ctx.rd8(pairs), ctx.rd8(pairs + 4 * 0x1a - 1), ctx.rd8(pairs + 4 * 0x1a)), (0, 0, 0xff));
    assert_eq!((ctx.rd8(enabled), ctx.rd8(enabled + 4 * 0x16 - 1), ctx.rd8(enabled + 4 * 0x16)), (0, 0, 0xff));
    assert_eq!(ctx.rd8(GRID_8X5 + 39), 0);
}
