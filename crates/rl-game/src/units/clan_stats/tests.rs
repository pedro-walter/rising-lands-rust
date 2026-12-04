use super::*;
use crate::layout::players::clan_entry;
use crate::port::testing::FlatBackend;

const TABLE: u32 = 0x0064_0000;

#[test]
fn the_byte_at_da_is_capped_by_the_clan_entry() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, TABLE);
    let r = TABLE + 2 * Unit::STRIDE;
    ctx.wr8(r, 1);
    ctx.wr8(r + 1, 4);
    let e = clan_entry(1, 4);
    e.set_b10(&mut ctx, 5);
    assert_eq!(type4_cap_reg(&mut ctx, 1) & 0xff, 15);
    add_capped_da(&mut ctx, 2, 10);
    assert_eq!(ctx.rd8(r + 0xda), 10);
    add_capped_da(&mut ctx, 2, 10);
    assert_eq!(ctx.rd8(r + 0xda), 15);
}
