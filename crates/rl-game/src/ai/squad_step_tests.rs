//! Tests of [`super::squad_steps`]: what the script has the units of a squad do. Its moves between
//! squads are in [`super::squad_tests`].

use super::squad_steps::*;
use super::squads;
use super::steps::{NO, YES};
use crate::buildings::test_world::*;
use crate::groups::List;
use crate::layout::ai::*;
use crate::layout::map::{Footprint, TILE_AUX_PTR};
use crate::layout::units::{Unit, unit};
use crate::port::{Ctx, Mem};

/// A squad of the computer with these units: (slot, type, state).
fn crew(ctx: &mut Ctx, units: &[(u16, u8, u8)]) -> u32 {
    let mut slots = vec![];
    for &(slot, kind, state) in units {
        put(ctx, slot, AI, kind, 0x1010 + slot).set_state(ctx, state);
        slots.push(slot);
    }
    squad(ctx, 3, &slots)
}

fn handlers(ctx: &Ctx, s: u32) -> u16 {
    Squad::at(s).w16(ctx)
}

fn states<const N: usize>(ctx: &Ctx, slots: [u16; N]) -> [u8; N] {
    slots.map(|s| unit(ctx, s as u32).state(ctx))
}

fn u(ctx: &Ctx, slot: u16) -> Unit {
    unit(ctx, slot as u32)
}

#[test]
fn workers_are_sent_to_build() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = crew(c, &[(1, 9, 7), (2, 9, 4), (3, 9, 5)]);
    // Unit 3 is at work inside: it comes out first, and the field's count goes down.
    u(c, 3).set_on_map(c, 0);
    Footprint::at(0).set_anchor(c, 0x1013);
    c.wr8(TILE_AUX_PTR.get(c) + 0x1013, 5);
    c.wr8(TILE_AUX_PTR.get(c) + 0x1014, 5);
    assert_eq!(script(c, super::squad_steps::build, &[9, 0x2020, s]), YES);
    for slot in [1, 3] {
        let u = u(c, slot);
        assert_eq!((u.state(c), u.site_kind(c), u.work_tile(c), u.goal(c)), (0xb, 9, 0x2020, 0x2020));
    }
    assert_eq!(
        (u(c, 3).on_map(c), c.rd8(TILE_AUX_PTR.get(c) + 0x1013), c.rd8(TILE_AUX_PTR.get(c) + 0x1014)),
        (1, 4, 4)
    );
    assert_eq!((u(c, 2).state(c), u(c, 2).work_tile(c), handlers(c, s)), (4, NONE, 1));
}

#[test]
fn a_unit_on_the_map_in_state_five_is_not_placed_again() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = crew(c, &[(3, 9, 5)]);
    Footprint::at(0).set_anchor(c, 0x1013);
    c.wr8(TILE_AUX_PTR.get(c) + 0x1013, 5);
    script(c, super::squad_steps::build, &[9, 0x2020, s]);
    assert_eq!((c.rd8(TILE_AUX_PTR.get(c) + 0x1013), u(c, 3).work_tile(c)), (5, 0x2020));
}

#[test]
fn the_squad_repairs_a_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = crew(c, &[(1, 9, 7), (2, 9, 0)]);
    house(c, 7, AI, 5, 0x2020);
    assert_eq!(script(c, repair, &[7, s]), YES);
    let one = u(c, 1);
    assert_eq!((one.state(c), one.work_tile(c), one.order_target(c)), (0xf, 0x2020, 7));
    assert_eq!((u(c, 2).state(c), u(c, 2).order_target(c), handlers(c, s)), (0, NONE, 3));
}

#[test]
fn a_squad_goes_into_a_building() {
    for (step, set) in [(enter_building as fn(&mut Ctx, u32) -> u32, 2), (activate_building, 4)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        let s = crew(c, &[(1, 0, 7), (2, 0, 4)]);
        house(c, 7, AI, 5, 0x2020);
        assert_eq!(script(c, step, &[7, s]), YES);
        assert_eq!(states(c, [1, 2]), [0xd, 4], "the dead one is only given the building");
        assert_eq!([1, 2].map(|i| u(c, i).order_target(c)), [7, 7]);
        assert_eq!((u(c, 1).goal(c), handlers(c, s)), (0x2020, set));
    }
}

#[test]
fn a_squad_gets_into_a_vehicle() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = crew(c, &[(1, 0, 7), (2, 0, 4)]);
    put(c, 9, AI, 0xb, 0x2222);
    assert_eq!(script(c, enter_vehicle, &[s, 9]), YES);
    let one = u(c, 1);
    assert_eq!((one.state(c), one.target(c), one.goal(c), one.order_target(c)), (0xd, 9, 0x2222, NONE));
    assert_eq!((u(c, 2).target(c), handlers(c, s)), (NONE, 8));
}

#[test]
fn the_fed_vehicle_lets_its_followers_out() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = crew(c, &[(1, 0xb, 7), (2, 0xb, 0)]);
    for (vehicle, rider) in [(1u16, 5u16), (2, 6)] {
        put(c, rider, AI, 0, 0x1010 + vehicle);
        crate::groups::add(c, List::from_address(u(c, vehicle).load_len_addr()), 1, rider);
    }
    assert_eq!(script(c, empty_vehicle, &[s]), YES);
    assert_eq!((u(c, 1).load_len(c), u(c, 2).load_len(c)), (0, 1), "the dead one keeps its rider");
}

#[test]
fn a_squad_is_moved_except_those_that_are_attacking() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = crew(c, &[(1, 0, 7), (2, 0, 1), (3, 0, 1), (4, 0, 0)]);
    u(c, 2).set_target(c, 9);
    assert_eq!(script(c, move_squad, &[s, 0x3030]), YES);
    assert_eq!(states(c, [1, 2, 3, 4]), [2, 1, 2, 0]);
    assert_eq!([1, 2, 3].map(|i| u(c, i).goal(c)), [0x3030, 0x1012, 0x3030]);
}

#[test]
fn idle_units_on_the_map_go_to_their_tiles() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let s = crew(c, &[(1, 0, 7), (2, 0, 7)]);
    u(c, 2).set_on_map(c, 0);
    for slot in [1, 2] {
        u(c, slot).set_next_tile(c, 0x2525);
    }
    assert_eq!(script(c, idle, &[s]), YES);
    assert_eq!([1, 2].map(|i| (u(c, i).state(c), u(c, i).goal(c))), [(2, 0x2525), (7, 0x1012)]);
}

#[test]
fn the_squad_attacks_a_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    // Workers (type 9) do not fight.
    let s = crew(c, &[(1, 0, 7), (2, 9, 7), (3, 0, 0)]);
    house(c, 7, OTHER, 5, 0x2020);
    assert_eq!(script(c, attack_building, &[7, s]), YES);
    assert_eq!(attacking(c, 1), Some((3, 7)));
    assert_eq!((attacking(c, 2), u(c, 2).state(c), u(c, 3).state(c)), (None, 2, 0));
}

#[test]
fn a_new_worker_is_born_into_a_building_and_the_busy_squad() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let busy = squad(c, 10, &[]);
    let h = house(c, 7, OTHER, 1, 0x2020);
    assert_eq!(script(c, |c, a| grant_workers(c, a, 0), &[7]), YES);
    let slot = members(c, busy)[0];
    let w = u(c, slot);
    assert_eq!((w.kind(c), w.owner(c), w.state(c)), (9, OTHER, 0xe));
    assert_eq!(entries(c, list(h)), [(1, slot)]);
    assert_eq!(squads::head(c, super::test_world::CLAN, 10), busy as i32);
}

#[test]
fn a_full_building_gets_no_worker() {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let busy = squad(c, 10, &[]);
    let h = house(c, 7, AI, 1, 0x2020);
    crate::groups::reset(c, List::from_address(list(h)), 0);
    assert_eq!(script(c, |c, a| grant_workers(c, a, 0), &[7]), NO);
    assert_eq!(members(c, busy), []);
}
