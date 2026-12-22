use super::test_world::*;
use super::threats::{find_threat, has_group_units, target_in_range, target_near};
use crate::layout::buildings::{Building, TURRET_RANGE_BUILDINGS};
use crate::layout::players::clan_entry;
use crate::port::{Ctx, Mem};

const AT: u16 = 0x1010;
const CATAPULT: u8 = 0xa;
const CANNON: u8 = 0xb;
const BARRACKS: u8 = 1;

/// A building of `owner` with a unit of type 9 in its list.
fn manned(ctx: &mut Ctx, id: u16, owner: u8, kind: u8, tile: u16) -> Building {
    let h = house(ctx, id, owner, kind, tile);
    member(ctx, h, 100 + id, 9, tile);
    h
}

#[test]
fn group_units_count_by_kind_of_building() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, AT);
    let count = |ctx: &mut Ctx, kind| has_group_units(ctx, h.addr, kind);
    assert!(![BARRACKS, 2, 0x15].iter().any(|&k| count(&mut ctx, k)));
    member(&mut ctx, h, 1, 0, AT);
    // A plain unit counts for the types 2 and 0x15 only.
    assert_eq!([BARRACKS, 2, 0x15].map(|k| count(&mut ctx, k)), [false, true, true]);
    member(&mut ctx, h, 2, 9, AT);
    assert_eq!([BARRACKS, 2, 0x15].map(|k| count(&mut ctx, k)), [true; 3]);
}

#[test]
fn a_worker_of_type_9_is_not_enough_for_type_0x15() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, BARRACKS, AT);
    member(&mut ctx, h, 1, 3, AT);
    assert_eq!([BARRACKS, 2, 0x15].map(|k| has_group_units(&mut ctx, h.addr, k)), [false; 3]);
}

#[test]
fn the_first_manned_enemy_within_range_is_the_threat() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, CANNON, AT);
    TURRET_RANGE_BUILDINGS.set(&mut ctx, 5);
    // Out of range: 6 tiles away.
    manned(&mut ctx, 2, OTHER, BARRACKS, AT + 6);
    assert_eq!(find_threat(&mut ctx, 1), 0xffff);
    // In range: 5 tiles away in a straight line, id order.
    manned(&mut ctx, 5, OTHER, BARRACKS, AT + 0x500);
    manned(&mut ctx, 4, OTHER, BARRACKS, AT + 0x304);
    assert_eq!(find_threat(&mut ctx, 1), 4);
    // 3 across and 4 down is exactly 5; 4 across and 4 down is more.
    Building::at(4).set_tile(&mut ctx, AT + 0x404);
    assert_eq!(find_threat(&mut ctx, 1), 5);
}

#[test]
fn unmanned_free_neutral_allied_and_type_0x11_buildings_are_no_threat() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, CANNON, AT);
    TURRET_RANGE_BUILDINGS.set(&mut ctx, 5);
    house(&mut ctx, 2, OTHER, BARRACKS, AT + 2);
    manned(&mut ctx, 3, OTHER, BARRACKS, AT + 2).set_state(&mut ctx, 0);
    manned(&mut ctx, 4, NOBODY, BARRACKS, AT + 2);
    manned(&mut ctx, 5, HUMAN, BARRACKS, AT + 2);
    manned(&mut ctx, 6, OTHER, 0x11, AT + 2);
    assert_eq!(find_threat(&mut ctx, 1), 0xffff);
    manned(&mut ctx, 7, OTHER, BARRACKS, AT + 2);
    assert_eq!(find_threat(&mut ctx, 1), 7);
    crate::layout::players::player(&ctx, OTHER as u32).set_ally_mask(&mut ctx, 1 << HUMAN);
    assert_eq!(find_threat(&mut ctx, 1), 0xffff, "allies are not shot at");
}

/// Whether the turret has the target in range (AL).
fn in_range(ctx: &mut Ctx, mode: u8, other: u16) -> u32 {
    target_in_range(ctx, 1, mode, other) & 0xff
}

#[test]
fn only_turrets_have_a_range() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, BARRACKS, AT);
    put(&mut ctx, 1, OTHER, 0, AT);
    assert_eq!(target_in_range(&mut ctx, 1, 1, 1), 0);
}

#[test]
fn a_unit_is_in_range_up_to_seven_tiles_plus_the_clan_bonus() {
    let mut b = town();
    let mut ctx = b.ctx();
    for kind in [CATAPULT, CANNON] {
        house(&mut ctx, 1, HUMAN, kind, AT);
        put(&mut ctx, 1, OTHER, 0, AT + 7);
        assert_eq!(in_range(&mut ctx, 1, 1), 1);
        put(&mut ctx, 1, OTHER, 0, AT + 8);
        assert_eq!(in_range(&mut ctx, 1, 1), 0);
        clan_entry(HUMAN as u32, 0xb).set_b6(&mut ctx, 1);
        assert_eq!(in_range(&mut ctx, 1, 1), 1, "field 4 of entry 0xb is added");
        clan_entry(HUMAN as u32, 0xb).set_b6(&mut ctx, 0);
    }
    // The distance is squared: 5 across and 5 down is above 7, 4 and 5 below.
    put(&mut ctx, 1, OTHER, 0, AT + 0x505);
    assert_eq!(in_range(&mut ctx, 1, 1), 0);
    put(&mut ctx, 1, OTHER, 0, AT + 0x504);
    assert_eq!(in_range(&mut ctx, 1, 1), 1);
}

#[test]
fn neutral_targets_and_a_catapult_on_type_0x10_units_are_refused() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, CATAPULT, AT);
    put(&mut ctx, 1, NOBODY, 0, AT);
    assert_eq!(target_in_range(&mut ctx, 1, 1, 1), 0);
    put(&mut ctx, 1, OTHER, 0x10, AT);
    assert_eq!(target_in_range(&mut ctx, 1, 1, 1), 0);
    Building::at(1).set_kind(&mut ctx, CANNON);
    assert_eq!(in_range(&mut ctx, 1, 1), 1, "the cannon takes them");
    house(&mut ctx, 2, NOBODY, BARRACKS, AT);
    assert_eq!(target_in_range(&mut ctx, 1, 3, 2), 0);
}

#[test]
fn a_building_target_is_measured_to_its_occupied_centre() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, CANNON, AT);
    house(&mut ctx, 2, OTHER, BARRACKS, AT + 7);
    assert_eq!(in_range(&mut ctx, 3, 2), 1);
    Building::at(2).set_tile(&mut ctx, AT + 8);
    assert_eq!(in_range(&mut ctx, 3, 2), 0);
}

#[test]
fn mode_5_answers_with_the_table_value_and_mode_0_reads_the_stack() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, CANNON, AT);
    clan_entry(HUMAN as u32, 0xb).set_b6(&mut ctx, 2);
    assert_eq!(in_range(&mut ctx, 5, 0), 0);
    // The stale words the original never writes, 7 columns right of the turret.
    // Below the return address of the call.
    let frame = ctx.sp() - 4 - 0x24;
    ctx.wr16(frame + 0xc, (AT & 0xff) + 7);
    ctx.wr16(frame, AT >> 8);
    assert_eq!(in_range(&mut ctx, 0, 0), 1);
}

#[test]
fn a_building_without_a_target_answers_0xff00() {
    let mut b = town();
    let mut ctx = b.ctx();
    house(&mut ctx, 1, HUMAN, CANNON, AT);
    assert_eq!(target_near(&mut ctx, 1, 0), 0xff00);
}

#[test]
fn a_unit_target_stays_while_active_owned_and_near() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, CANNON, AT);
    h.set_target(&mut ctx, 3);
    h.set_tag(&mut ctx, 1);
    let u = put(&mut ctx, 3, OTHER, 0, AT + 7);
    let near = |ctx: &mut Ctx| target_near(ctx, 1, 0) & 0xff;
    assert_eq!(near(&mut ctx), 1);
    put(&mut ctx, 3, OTHER, 0, AT + 8);
    assert_eq!(near(&mut ctx), 0);
    put(&mut ctx, 3, OTHER, 0, AT);
    for state in [0, 4, 0xe] {
        u.set_state(&mut ctx, state);
        assert_eq!(near(&mut ctx), 0, "state {state:#x}");
    }
    u.set_state(&mut ctx, 7);
    u.set_owner(&mut ctx, NOBODY);
    assert_eq!(near(&mut ctx), 0);
}

#[test]
fn the_range_of_a_type_without_one_is_the_callers() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, 9, AT);
    h.set_target(&mut ctx, 3);
    h.set_tag(&mut ctx, 1);
    put(&mut ctx, 3, OTHER, 0, AT + 3);
    assert_eq!(target_near(&mut ctx, 1, 3) & 0xff, 1);
    assert_eq!(target_near(&mut ctx, 1, 2) & 0xff, 0);
}

#[test]
fn a_building_target_is_near_within_ten_tiles_while_it_stands() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = house(&mut ctx, 1, HUMAN, CANNON, AT);
    h.set_target(&mut ctx, 2);
    h.set_tag(&mut ctx, 3);
    let t = house(&mut ctx, 2, OTHER, BARRACKS, AT + 10);
    let near = |ctx: &mut Ctx| target_near(ctx, 1, 0) & 0xff;
    assert_eq!(near(&mut ctx), 1);
    t.set_tile(&mut ctx, AT + 11);
    assert_eq!(near(&mut ctx), 0);
    t.set_tile(&mut ctx, AT);
    t.set_state(&mut ctx, 0);
    assert_eq!(near(&mut ctx), 0, "gone");
    t.set_state(&mut ctx, 4);
    h.set_owner(&mut ctx, NOBODY);
    assert_eq!(near(&mut ctx), 0);
    h.set_owner(&mut ctx, HUMAN);
    h.set_tag(&mut ctx, 2);
    assert_eq!(near(&mut ctx), 0, "no such tag");
}

#[test]
fn a_target_is_near_within_the_range_of_the_building_type() {
    for (kind, range) in [(0, 0x14), (2, 10), (4, 5), (0xa, 7), (0x11, 4), (0x13, 4), (0x15, 4), (1, 8), (0x14, 8)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let h = house(&mut ctx, 1, HUMAN, kind, AT);
        h.set_target(&mut ctx, 3);
        h.set_tag(&mut ctx, 1);
        put(&mut ctx, 3, OTHER, 0, AT + range);
        assert_eq!(target_near(&mut ctx, 1, 0) & 0xff, 1, "kind {kind:#x}");
        put(&mut ctx, 3, OTHER, 0, AT + range + 1);
        assert_eq!(target_near(&mut ctx, 1, 0) & 0xff, 0, "kind {kind:#x}");
    }
}
