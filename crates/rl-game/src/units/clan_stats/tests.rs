use super::*;
use crate::layout::players::clan_entry;
use crate::layout::units::UNITS_PTR;
use crate::port::testing::FlatBackend;

const TABLE: u32 = 0x0064_0000;

#[test]
fn the_byte_at_da_is_capped_by_the_clan_entry() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, TABLE);
    let r = Unit::from_addr(TABLE).offset(2);
    r.set_owner(&mut ctx, 1);
    r.set_kind(&mut ctx, 4);
    let e = clan_entry(1, 4);
    e.set_b10(&mut ctx, 5);
    assert_eq!(type4_cap_reg(&mut ctx, 1) & 0xff, 15);
    add_capped_da(&mut ctx, 2, 10);
    assert_eq!(r.byte_da(&ctx), 10);
    add_capped_da(&mut ctx, 2, 10);
    assert_eq!(r.byte_da(&ctx), 15);
}
