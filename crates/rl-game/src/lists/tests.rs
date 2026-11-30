use super::*;
use crate::port::testing::FlatBackend;

#[test]
fn remove_shifts_later_slots_and_clears_flags_up_to_the_match() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, 0x40_5000);
    let list = UnitList::at(1);
    list.set_len(&mut ctx, 3);
    for (j, v) in [7u16, 9, 11].into_iter().enumerate() {
        ctx.wr16(list.addr + 2 * (j as u32 + 1), v);
    }
    for slot in [7u32, 9, 11] {
        unit(&ctx, slot).set_list_flag(&mut ctx, 1);
    }
    remove(&mut ctx, 9, 1);
    assert_eq!(list.len(&ctx), 2);
    assert_eq!([ctx.rd16(list.addr + 2), ctx.rd16(list.addr + 4)], [7, 11]);
    let flags = [7u32, 9, 11].map(|s| unit(&ctx, s).list_flag(&ctx));
    assert_eq!(flags, [1, 0, 1], "only the unit named by the value loses its flag");
}

#[test]
fn remove_of_a_missing_value_only_clears_flags() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, 0x40_5000);
    let list = UnitList::at(0);
    list.set_len(&mut ctx, 2);
    ctx.wr16(list.addr + 2, 4);
    ctx.wr16(list.addr + 4, 5);
    unit(&ctx, 4).set_list_flag(&mut ctx, 1);
    unit(&ctx, 8).set_list_flag(&mut ctx, 1);
    remove(&mut ctx, 8, 0);
    assert_eq!(list.len(&ctx), 2);
    assert_eq!(unit(&ctx, 8).list_flag(&ctx), 0, "the value's unit is cleared on each pass");
    assert_eq!(unit(&ctx, 4).list_flag(&ctx), 1);
}

#[test]
fn first_slot_and_len_keep_the_index_bits_above_16() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    assert_eq!(first_slot_reg(&mut ctx, 0), 0xffff);
    UnitList::at(0).set_len(&mut ctx, 1);
    ctx.wr16(UnitList::at(0).addr + 2, 0x1234);
    assert_eq!(first_slot_reg(&mut ctx, 0), 0x1234);
    assert_eq!(len_reg(&mut ctx, 0x80), 0x0001_0000, "0x80 << 9 = 0x10000 above the count word");
    assert_eq!(len_flags(&mut ctx, 0), 1);
}
