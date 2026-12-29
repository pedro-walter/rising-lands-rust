//! Tests of [`super::walk`], on the synthetic map of [`crate::units::test_world`].

use super::walk::*;
use crate::layout::buildings::Building;
use crate::layout::units::{Unit, UnitList, unit};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};
use crate::units::test_world::{put, world};

/// Puts units `(slot, owner, kind)`, idle and on the map, on list `clan`.
pub(super) fn listed(ctx: &mut Ctx, clan: u8, units: &[(u16, u8, u8)]) {
    for &(slot, owner, kind) in units {
        put(ctx, slot, owner, kind, 0x0505).set_on_map(ctx, 1);
    }
    entries(ctx, clan, &units.iter().map(|u| u.0).collect::<Vec<_>>());
}

pub(super) fn entries(ctx: &mut Ctx, clan: u8, slots: &[u16]) {
    let list = UnitList::at(clan as u32);
    list.set_len(ctx, slots.len() as u16);
    for (i, &s) in (0..).zip(slots) {
        ctx.wr16(list.addr + 2 + 2 * i, s);
    }
}

fn u(ctx: &Ctx, slot: u16) -> Unit {
    unit(ctx, slot as u32)
}

/// Unit 3 of the list is dead (state 0).
fn kill(ctx: &mut Ctx, slot: u16) {
    u(ctx, slot).set_state(ctx, 0);
}

#[test]
fn fields_are_set_on_every_active_unit_of_the_list() {
    let mut b = world();
    let c = &mut b.ctx();
    listed(c, 0, &[(1, 0, 1), (2, 1, 1), (3, 0, 1)]);
    kill(c, 3);
    let dead = (u(c, 3).dest_mode(c), u(c, 3).dest(c));
    set_fields_all(c, 0, 7, 0x1234, 9);
    for s in [1, 2] {
        assert_eq!((u(c, s).dest_mode(c), u(c, s).dest(c), u(c, s).action_arg(c)), (7, 0x1234, 9));
    }
    assert_eq!((u(c, 3).dest_mode(c), u(c, 3).dest(c)), dead);
}

#[test]
fn type_0e_units_of_the_clan_start_their_round() {
    let mut b = world();
    let c = &mut b.ctx();
    listed(c, 0, &[(1, 0, 0xe), (2, 1, 0xe), (3, 0, 1), (4, 0, 0xe), (5, 0, 0xe)]);
    kill(c, 4);
    u(c, 5).set_state(c, 0x16);
    send_type_0e(c, 0, 0x0a0b);
    assert_eq!((u(c, 1).state(c), u(c, 1).work_tile(c), u(c, 1).waypoint_count(c)), (0x16, 0x0a0b, 0));
    assert_eq!((u(c, 2).state(c), u(c, 3).state(c), u(c, 4).state(c)), (7, 7, 0));
    // A unit already on its round queues the tile.
    assert_eq!((u(c, 5).waypoint_count(c), u(c, 5).waypoints(c, 0)), (1, 0x0a0b));
}

#[test]
fn only_the_first_type_4_unit_of_the_clan_starts() {
    let mut b = world();
    let c = &mut b.ctx();
    listed(c, 0, &[(1, 0, 4), (2, 1, 4), (3, 0, 1), (4, 0, 4), (5, 0, 4)]);
    kill(c, 1);
    start_first_type_4(c, 0, 3, 5, 0x0102);
    assert_eq!((u(c, 4).state(c), u(c, 4).spell(c), u(c, 4).target_mode(c), u(c, 4).target(c)), (0x18, 3, 5, 0x0102));
    assert_eq!((u(c, 1).state(c), u(c, 2).state(c), u(c, 3).state(c), u(c, 5).state(c)), (0, 7, 7, 7));
}

#[test]
fn a_type_0e_unit_is_ready_at_ten_or_at_its_count() {
    let mut b = world();
    let c = &mut b.ctx();
    // An empty list keeps the caller's upper bytes.
    entries(c, 0, &[]);
    assert_eq!(any_type_0e_ready(c, 0x1234_5600), 0x1234_5600);
    listed(c, 0, &[(1, 1, 0xe), (2, 0, 1), (3, 0, 0xe), (4, 0, 0xe)]);
    // Units of another clan or type and dead ones do not count, even at 10.
    u(c, 1).set_waypoint_count(c, 10);
    u(c, 2).set_waypoint_count(c, 10);
    u(c, 3).set_waypoint_count(c, 10);
    kill(c, 3);
    u(c, 4).set_byte_da(c, 5);
    u(c, 4).set_waypoint_count(c, 4);
    assert_eq!(any_type_0e_ready(c, 0), 0);
    // On its round it counts one more, which makes 5 of 5.
    u(c, 4).set_state(c, 0x16);
    assert_eq!(any_type_0e_ready(c, 0), 1);
    u(c, 4).set_state(c, 7);
    u(c, 4).set_waypoint_count(c, 5);
    assert_eq!(any_type_0e_ready(c, 0), 1);
    u(c, 4).set_byte_da(c, 200);
    u(c, 4).set_waypoint_count(c, 9);
    assert_eq!(any_type_0e_ready(c, 0), 0);
    u(c, 4).set_waypoint_count(c, 10);
    assert_eq!(any_type_0e_ready(c, 0), 1);
}

#[test]
fn a_type_7_unit_is_ready_only_at_ten_and_leaves_the_high_byte() {
    let mut b = world();
    let c = &mut b.ctx();
    entries(c, 0, &[]);
    assert_eq!(any_type_07_ready(c, 0x1234_5600), 0x1234_5600);
    listed(c, 0, &[(1, 1, 7), (2, 0, 5), (3, 0, 7), (4, 0, 7)]);
    for s in [1, 2, 3] {
        u(c, s).set_waypoint_count(c, 10);
    }
    kill(c, 3);
    u(c, 4).set_waypoint_count(c, 0x1234);
    assert_eq!(any_type_07_ready(c, 0), 0x1200);
    u(c, 4).set_waypoint_count(c, 10);
    assert_eq!(any_type_07_ready(c, 0) as u8, 1);
    // The last unit not getting as far as the word leaves 0.
    entries(c, 0, &[2]);
    u(c, 4).set_waypoint_count(c, 0x1234);
    assert_eq!(any_type_07_ready(c, 0x5500), 0);
}

#[test]
fn changed_units_enter_the_building() {
    let mut b = world();
    let c = &mut b.ctx();
    listed(c, 0, &[(1, 0, 1), (2, 0, 1), (3, 0, 1)]);
    u(c, 1).set_health(c, 1);
    u(c, 3).set_health(c, 1);
    kill(c, 3);
    let order = u(c, 2).order_target(c);
    enter_changed(c, 0, 3);
    assert_eq!((u(c, 1).state(c), u(c, 1).order_target(c)), (0xd, 3));
    assert_eq!((u(c, 2).state(c), u(c, 2).order_target(c)), (7, order), "unchanged");
    assert_eq!((u(c, 3).state(c), u(c, 3).order_target(c)), (0, order), "dead");
}

#[test]
fn listable_depends_on_state_mode_and_being_on_the_map() {
    let mut b = world();
    let c = &mut b.ctx();
    let p = put(c, 1, 0, 1, 0x0505);
    let table = unit(c, 0).address(c);
    p.set_on_map(c, 1);
    assert_eq!(listable_reg(c, 1), (table & !0xff) | 1);
    p.set_on_map(c, 0);
    assert_eq!(listable_reg(c, 1), table & !0xff);
    p.set_on_map(c, 1);
    p.set_state(c, 0xe);
    assert_eq!(listable_reg(c, 1), p.address(c) & !0xff);
    // A type 0x10 in state 0xd only with mode 0x32.
    p.set_kind(c, 0x10);
    p.set_state(c, 0xd);
    assert_eq!(listable_reg(c, 1), 0);
    p.set_mode(c, 0x32);
    assert_eq!(listable_reg(c, 1) as u8, 1);
    p.set_mode(c, 0);
    p.set_state(c, 7);
    assert_eq!(listable_reg(c, 1) as u8, 1, "the mode matters in state 0xd only");
}

#[test]
fn a_unit_joins_its_owners_list_once_while_there_is_room() {
    let mut b = world();
    let c = &mut b.ctx();
    entries(c, 0, &[]);
    put(c, 1, 0, 1, 0x0505).set_on_map(c, 1);
    put(c, 2, 1, 1, 0x0505).set_on_map(c, 1);
    put(c, 3, 0, 1, 0x0505).set_on_map(c, 0);
    put(c, 4, 0, 1, 0x0505).set_on_map(c, 1);
    kill(c, 4);
    for s in [1, 1, 2, 3, 4] {
        add_to_list(c, s, 0);
    }
    let list = UnitList::at(0);
    assert_eq!((list.len(c), c.rd16(list.addr + 2), u(c, 1).list_flag(c)), (1, 1, 1));
    assert_eq!((u(c, 2).list_flag(c), u(c, 3).list_flag(c), u(c, 4).list_flag(c)), (0, 0, 0));
    // 0xfe entries take one more, 0xff none.
    list.set_len(c, 0xfe);
    put(c, 5, 0, 1, 0x0505).set_on_map(c, 1);
    add_to_list(c, 5, 0);
    assert_eq!((list.len(c), c.rd16(list.addr + 2 + 0xfe * 2)), (0xff, 5));
    put(c, 6, 0, 1, 0x0505).set_on_map(c, 1);
    add_to_list(c, 6, 0);
    assert_eq!((list.len(c), u(c, 6).list_flag(c)), (0xff, 0));
}

/// Whether list 0 (of `kinds`, in slots 1..) may join, in `mode`, unit or building `id`.
fn admit(b: &mut FlatBackend, kinds: &[u8], mode: u8, id: u16) -> u8 {
    let c = &mut b.ctx();
    let units: Vec<_> = (1..).zip(kinds).map(|(s, &k)| (s, 0, k)).collect();
    listed(c, 0, &units);
    admits(c, 0, mode, id)
}

#[test]
fn a_flagged_unit_or_another_mode_admits_nothing() {
    let mut b = world();
    put(&mut b.ctx(), 40, 0, 0xc, 0);
    assert_eq!(admit(&mut b, &[1], 1, 40), 1);
    assert_eq!(admit(&mut b, &[1], 2, 40), 0);
    listed(&mut b.ctx(), 0, &[(1, 0, 1), (2, 0, 1)]);
    let c = &mut b.ctx();
    u(c, 2).set_flags_dc(c, 4);
    assert_eq!(admits(c, 0, 1, 40), 0);
    // Flag on a dead unit does not count.
    kill(c, 2);
    assert_eq!(admits(c, 0, 1, 40), 1);
}

#[test]
fn a_unit_is_admitted_by_type() {
    let mut b = world();
    for (id, kind) in [(40, 0xb), (41, 0xf), (42, 0x10), (43, 5), (44, 0x11)] {
        put(&mut b.ctx(), id, 0, kind, 0);
    }
    assert_eq!(admit(&mut b, &[1, 2], 1, 40), 1);
    assert_eq!(admit(&mut b, &[1], 1, 41), 1);
    assert_eq!(admit(&mut b, &[1], 1, 42), 0, "type 0x10");
    assert_eq!(admit(&mut b, &[1], 1, 43), 0, "not of class 0b-11");
    assert_eq!(admit(&mut b, &[1, 3], 1, 40), 0, "a type 3 is not class B");
    assert_eq!(admit(&mut b, &[], 1, 40), 0);
    assert_eq!(admit(&mut b, &[1, 2], 1, 44), 1);
    assert_eq!(admit(&mut b, &[1, 8], 1, 44), 0, "a type 0x11 with a type 8");
    assert_eq!(admit(&mut b, &[1, 8], 1, 40), 1, "only type 0x11 minds a type 8");
}

#[test]
fn a_building_is_admitted_by_type_owner_and_the_list() {
    let mut b = world();
    // Buildings: (kind, owner). Kinds 0xa are the builders, 9 the walls' workers.
    let cases: &[(u8, u8, &[u8], u8)] = &[
        (9, 0, &[9], 0),
        (3, 0, &[9, 9], 1),
        (3, 200, &[9], 1),
        (3, 0, &[9, 1], 0),
        (3, 1, &[1], 0),
        (0x10, 1, &[0xa], 1),
        (0x10, 1, &[0xa, 1], 0),
        (0x10, 1, &[], 0),
        (0x10, 200, &[0xa], 1),
        (0x15, 0, &[1, 2], 1),
        (0x15, 0, &[3], 0),
        (0x15, 0, &[0xb], 0),
        (2, 0, &[1], 1),
        (2, 0, &[0xb], 0),
        (0x13, 0, &[1], 0),
        (0x12, 0, &[0x10], 1),
        (0x12, 0, &[0x10, 1], 0),
        (8, 0, &[1], 1),
        (7, 0, &[1], 0),
        (0xe, 0, &[1], 0),
        (0xe, 0, &[0xc], 1),
    ];
    for &(kind, owner, list, want) in cases {
        let c = &mut b.ctx();
        Building::at(5).set_kind(c, kind);
        Building::at(5).set_owner(c, owner);
        assert_eq!(admit(&mut b, list, 3, 5), want, "building {kind:#x} of {owner} for {list:?}");
    }
}

#[test]
fn a_barracks_takes_changed_or_unfinished_units() {
    let mut b = world();
    {
        let c = &mut b.ctx();
        Building::at(5).set_owner(c, 0);
        Building::at(5).set_kind(c, 0x13);
    }
    listed(&mut b.ctx(), 0, &[(1, 0, 1)]);
    let c = &mut b.ctx();
    assert_eq!(admits(c, 0, 3, 5), 0);
    u(c, 1).set_health(c, 1);
    assert_eq!(admits(c, 0, 3, 5), 1);
    // Type 0xe: class 0b-11 units that changed, or are not at 5.
    Building::at(5).set_kind(c, 0xe);
    listed(c, 0, &[(1, 0, 0xc), (2, 0, 0xd)]);
    for s in [1, 2] {
        u(c, s).set_byte_da(c, 5);
    }
    assert_eq!(admits(c, 0, 3, 5), 0);
    u(c, 2).set_byte_da(c, 4);
    assert_eq!(admits(c, 0, 3, 5), 1);
    u(c, 2).set_byte_da(c, 5);
    u(c, 1).set_health(c, 1);
    assert_eq!(admits(c, 0, 3, 5), 1);
}
