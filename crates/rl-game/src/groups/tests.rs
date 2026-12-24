use super::*;
use crate::port::testing::FlatBackend;

const LIST: u32 = 0x0063_0000;

#[test]
fn add_remove_and_count() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    reset(&mut ctx, LIST, 5);
    assert!(is_empty(&mut ctx, LIST));
    add(&mut ctx, LIST, 2, 77);
    add(&mut ctx, LIST, 2, 78);
    add(&mut ctx, LIST, 3, 77);
    assert_eq!(len(&mut ctx, LIST), 3);
    assert_eq!(MemberList::from_addr(LIST).count(&ctx), 3);
    assert_eq!(count_matching(&mut ctx, LIST, 2, 77), 1);
    assert_eq!(count_matching(&mut ctx, LIST, 3, 77), 1);
    assert_eq!(count_matching(&mut ctx, LIST, 3, 1), 0);
    assert_eq!(kind_at(&mut ctx, LIST, 2) & 0xff, 3);
    assert_eq!(value_at(&mut ctx, LIST, 1) & 0xffff, 78);
    assert_eq!(remove(&mut ctx, LIST, 2, 77) & 0xffff, 77);
    assert_eq!((len(&mut ctx, LIST), MemberList::from_addr(LIST).count(&ctx)), (2, 2));
    assert_eq!(value_at(&mut ctx, LIST, 0) & 0xffff, 78);
    assert_eq!(value_at(&mut ctx, LIST, 2) & 0xffff, 0);
    assert_eq!(remove(&mut ctx, LIST, 2, 99) & 0xffff, 0xffff);
    assert_eq!(len(&mut ctx, LIST), 2);
}

#[test]
fn units_are_matched_by_type() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    crate::layout::units::UNITS_PTR.set(&mut ctx, 0x0064_0000);
    Unit::from_addr(0x0064_0000).offset(1).set_kind(&mut ctx, 9);
    reset(&mut ctx, LIST, 4);
    add(&mut ctx, LIST, 1, 1);
    assert_eq!(count_matching(&mut ctx, LIST, 1, 9), 1);
    assert_eq!(has_plain_unit(&mut ctx, LIST) & 0xff, 1);
    assert_eq!(remove(&mut ctx, LIST, 1, 9) & 0xffff, 1);
    assert_eq!(MemberList::from_addr(LIST).count(&ctx), 0);
    assert_eq!(has_plain_unit(&mut ctx, LIST) & 0xff, 0);
    // A type that fails the test of has_plain_unit.
    Unit::from_addr(0x0064_0000).offset(1).set_kind(&mut ctx, 3);
    add(&mut ctx, LIST, 1, 1);
    assert_eq!(has_plain_unit(&mut ctx, LIST) & 0xff, 0);
}

#[test]
fn room_and_registers() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    reset(&mut ctx, LIST, 2);
    assert_eq!(has_room(&mut ctx, LIST, 1, 9) & 0xff, 1);
    assert_eq!(has_room(&mut ctx, LIST, 5, 3) & 0xff, 0);
    add(&mut ctx, LIST, 5, 1);
    add(&mut ctx, LIST, 5, 1);
    assert_eq!(has_room(&mut ctx, LIST, 5, 1) & 0xff, 0);
    assert_eq!(len_reg(&mut ctx, LIST), (LIST & 0xffff_0000) | 2);
    assert_eq!(is_empty_reg(&mut ctx, LIST), 0);
    clear(&mut ctx, LIST);
    assert_eq!(is_empty_reg(&mut ctx, LIST), 1);
}

#[test]
fn remove_at_shifts_the_later_entries() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    reset(&mut ctx, LIST, 5);
    add(&mut ctx, LIST, 2, 10);
    add(&mut ctx, LIST, 3, 11);
    add(&mut ctx, LIST, 6, 12);
    assert_eq!(remove_at(&mut ctx, LIST, 1), 11);
    assert_eq!((len(&mut ctx, LIST), MemberList::from_addr(LIST).count(&ctx)), (2, 2));
    assert_eq!((value_at(&mut ctx, LIST, 1) & 0xffff, kind_at(&mut ctx, LIST, 1) & 0xff), (12, 6));
    assert_eq!((value_at(&mut ctx, LIST, 2) & 0xffff, kind_at(&mut ctx, LIST, 2) & 0xff), (0, 0));
}
