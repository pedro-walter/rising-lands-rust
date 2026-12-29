use super::walk_tests::listed;
use super::*;
use crate::layout::units::UNITS_PTR;
use crate::port::testing::FlatBackend;
use crate::units::test_world::world;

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

#[test]
fn a_unit_is_on_the_list_of_its_owner_when_its_flag_is_set() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, 0x40_5000);
    let u = unit(&ctx, 3);
    u.set_owner(&mut ctx, 2);
    let upper = u.address() & !0xff;
    assert_eq!(unit_on_list_reg(&mut ctx, 2, 3), upper, "not on a list");
    u.set_list_flag(&mut ctx, 1);
    assert_eq!(unit_on_list_reg(&mut ctx, 2, 3), upper | 1);
    assert_eq!(unit_on_list_reg(&mut ctx, 1, 3), upper, "another owner");
}

#[test]
fn all_four_lists_are_emptied() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for i in 0..5 {
        UnitList::at(i).set_len(&mut ctx, 3);
    }
    clear_lens(&mut ctx);
    assert_eq!([0, 1, 2, 3, 4].map(|i| UnitList::at(i).len(&ctx)), [0, 0, 0, 0, 3]);
}

#[test]
fn a_unit_leaves_the_list_of_its_owner_only() {
    let mut b = world();
    let c = &mut b.ctx();
    listed(c, 1, &[(4, 1, 1), (5, 1, 1)]);
    for s in [4, 5] {
        unit(c, s).set_list_flag(c, 1);
    }
    leave(c, 4);
    assert_eq!((UnitList::at(1).len(c), c.rd16(UnitList::at(1).addr + 2), unit(c, 4).list_flag(c)), (1, 5, 0));
    // Without the flag nothing is removed.
    listed(c, 1, &[(4, 1, 1)]);
    unit(c, 4).set_list_flag(c, 0);
    leave(c, 4);
    assert_eq!(UnitList::at(1).len(c), 1);
}

#[test]
fn every_listed_unit_of_an_owner_leaves() {
    let mut b = world();
    let c = &mut b.ctx();
    listed(c, 0, &[(1, 0, 1), (2, 0, 1), (799, 0, 1)]);
    listed(c, 1, &[(3, 1, 1)]);
    for s in [1, 799, 3] {
        unit(c, s).set_list_flag(c, 1);
    }
    leave_all_of(c, 0);
    assert_eq!(UnitList::at(0).len(c), 1, "slot 2 had no flag");
    assert_eq!(c.rd16(UnitList::at(0).addr + 2), 2);
    assert_eq!([1, 799, 3].map(|s| unit(c, s).list_flag(c)), [0, 0, 1]);
    assert_eq!(UnitList::at(1).len(c), 1);
}

#[test]
fn listed_units_get_the_filter_value_and_others_lose_it() {
    let mut b = world();
    let c = &mut b.ctx();
    listed(c, 0, &[(1, 0, 1), (2, 0, 1), (3, 0, 1), (4, 1, 1), (5, 0, 1)]);
    // (flag, filter byte before)
    for (s, flag, filter) in [(1, 1, 0), (2, 0, 9), (3, 0, 7), (4, 1, 9), (5, 1, 0)] {
        unit(c, s).set_list_flag(c, flag);
        unit(c, s).set_filter_byte(c, filter);
    }
    unit(c, 5).set_state(c, 0);
    tag_listed_units(c, 0, 9);
    assert_eq!([1, 2, 3, 4, 5].map(|s| unit(c, s).filter_byte(c)), [9, 0, 7, 9, 0]);
}
