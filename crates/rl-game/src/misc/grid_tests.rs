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
