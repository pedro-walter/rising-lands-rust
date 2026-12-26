use super::*;
use crate::port::Mem;
use crate::port::testing::FlatBackend;

const LIST: List = List::At(MemberList::from_addr(0x0063_0000));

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
    assert_eq!(LIST.count(&ctx), 3);
    assert_eq!(count_matching(&mut ctx, LIST, 2, 77), 1);
    assert_eq!(count_matching(&mut ctx, LIST, 3, 77), 1);
    assert_eq!(count_matching(&mut ctx, LIST, 3, 1), 0);
    assert_eq!(kind_at(&mut ctx, LIST, 2) & 0xff, 3);
    assert_eq!(value_at(&mut ctx, LIST, 1) & 0xffff, 78);
    assert_eq!(remove(&mut ctx, LIST, 2, 77) & 0xffff, 77);
    assert_eq!((len(&mut ctx, LIST), LIST.count(&ctx)), (2, 2));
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
    assert_eq!(LIST.count(&ctx), 0);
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
    assert_eq!(len_reg(&mut ctx, LIST), (LIST.address() & 0xffff_0000) | 2);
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
    assert_eq!((len(&mut ctx, LIST), LIST.count(&ctx)), (2, 2));
    assert_eq!((value_at(&mut ctx, LIST, 1) & 0xffff, kind_at(&mut ctx, LIST, 1) & 0xff), (12, 6));
    assert_eq!((value_at(&mut ctx, LIST, 2) & 0xffff, kind_at(&mut ctx, LIST, 2) & 0xff), (0, 0));
}

/// Every owner a list can have, with the address the original has for it.
fn owners() -> [(List, u32); 6] {
    [
        (Building::at(3).members(), 0x49a0c8 + 3 * 0x114 + 0xc),
        (Building::at(999).members(), 0x49a0c8 + 999 * 0x114 + 0xc),
        // The unchecked "none" id: behind the image, as in the original.
        (Building::at(0xffff).members(), 0x49a0c8 + 0xffff * 0x114 + 0xc),
        (List::Clan(ClanList::of(3, 0x15)), 0x4dd6e8 + 3 * 0x8f0 + 0x15 * 0x68),
        (Unit::from_addr(0x0064_0000).offset(7).load(), 0x0064_0000 + 7 * 0x114 + 0xa),
        (LIST, 0x0063_0000),
    ]
}

#[test]
fn a_list_reads_and_writes_the_original_s_place() {
    for (list, at) in owners() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        assert_eq!((list.address(), list.into_reg()), (at, at));
        list.set_len(&mut ctx, 0x1101);
        list.set_slots(&mut ctx, 0x1202);
        list.set_word_4(&mut ctx, 0x1303);
        list.set_values(&mut ctx, 29, 0x1404);
        list.set_kinds(&mut ctx, 29, 0x15);
        list.set_count(&mut ctx, 0x1606);
        let (words, kind) =
            ctx.with_memory(|ctx| ([0, 2, 4, 6 + 29 * 2, 0x66].map(|off| ctx.rd16(at + off)), ctx.rd8(at + 0x42 + 29)));
        assert_eq!((words, kind), ([0x1101, 0x1202, 0x1303, 0x1404, 0x1606], 0x15), "{list:?}");
        let fields = [list.len(&ctx), list.slots(&ctx), list.word_4(&ctx), list.values(&ctx, 29), list.count(&ctx)];
        assert_eq!(fields, words, "{list:?}");
        assert_eq!(list.kinds(&ctx, 29), kind, "{list:?}");
        assert_eq!(list.value_low(&ctx, 29), words[3] as u8, "{list:?}");
    }
}

#[test]
fn an_address_in_a_register_tells_whose_list_it_is() {
    for id in [0, 3, 999] {
        assert_eq!(List::from_reg(Building::at(id).members().address()), Building::at(id).members());
    }
    for (clan, kind) in [(0, 0), (1, 2), (3, 0x15)] {
        let list = List::Clan(ClanList::of(clan, kind));
        assert_eq!(List::from_reg(list.address()), list);
    }
    // Other places of the two tables, past their ends, and memory of others.
    for at in [
        0,
        0x49a0c8,
        0x49a0c8 + 0xe,
        0x49a0c8 + 1000 * 0x114 + 0xc,
        0x4dd6e8 - 0x68,
        0x4dd6ea,
        0x4dd6e8 + 88 * 0x68,
        u32::MAX,
    ] {
        assert_eq!(List::from_reg(at), List::At(MemberList::from_addr(at)), "{at:#x}");
    }
    // A clan that is none goes on in the table or past it, as the original's sum does.
    assert_eq!(ClanList::of(200, 3).address(), 0x4dd6e8 + 200 * 0x8f0 + 3 * 0x68);
    assert_eq!(ClanList::of(255, 255).address(), 0x4dd6e8 + 255 * 0x8f0 + 255 * 0x68);
}

#[test]
fn the_ports_do_the_same_with_every_owner() {
    let run = |list: List| {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        crate::layout::units::UNITS_PTR.set(&mut ctx, 0x0066_0000);
        Unit::from_addr(0x0066_0000).offset(1).set_kind(&mut ctx, 9);
        reset(&mut ctx, list, 6);
        add(&mut ctx, list, 1, 1);
        add(&mut ctx, list, 2, 0x0177);
        add(&mut ctx, list, 6, 0x10);
        let found = (
            count_matching(&mut ctx, list, 1, 9),
            has_plain_unit(&mut ctx, list) & 0xff,
            has_room(&mut ctx, list, 1, 1),
        );
        let low =
            (len_reg(&mut ctx, list) as u16, kind_at(&mut ctx, list, 1) as u8, value_at(&mut ctx, list, 1) as u16);
        // The rest of the register is the list's address.
        let upper = [len_reg(&mut ctx, list), value_at(&mut ctx, list, 1)].map(|v| v & 0xffff_0000);
        assert_eq!(upper, [list.address() & 0xffff_0000; 2]);
        assert_eq!(kind_at(&mut ctx, list, 1) & !0xff, list.address() & !0xff);
        let gone = (remove(&mut ctx, list, 1, 9) as u16, remove_at(&mut ctx, list, 0));
        let mut bytes = vec![0; 0x68];
        ctx.with_memory(|ctx| ctx.rd_bytes(list.address(), &mut bytes));
        (found, low, gone, bytes)
    };
    let want = run(LIST);
    assert_eq!(((want.0.0, want.0.1), want.1, want.2), ((1, 1), (3, 2, 0x0177), (1, 0x0177)));
    for (list, _) in owners() {
        assert_eq!(run(list), want, "{list:?}");
    }
}
